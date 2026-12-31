//! VPN exclusiva de Fortune: perfil WARP por instalación + sing-box/WireGuard userspace.
use crate::proxy;
use serde_json::{json, Value};
use std::{
    io::Write,
    net::{IpAddr, TcpListener},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, Mutex},
    thread,
    time::{Duration, Instant},
};

static CHILD: Mutex<Option<Child>> = Mutex::new(None);
static PROVISION_CHILD: Mutex<Option<Child>> = Mutex::new(None);
static OPERATIONS: Mutex<()> = Mutex::new(());
static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static VPN_REQUESTED: AtomicBool = AtomicBool::new(false);
const HIDE_WINDOW: u32 = 0x0800_0000;
const BLOCKED_ROUTE: u16 = u16::MAX;
const WARP_TRACE: &str = "https://www.cloudflare.com/cdn-cgi/trace";

fn stop_slot(slot: &Mutex<Option<Child>>) {
    let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(mut child) = slot.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn stop_child() { stop_slot(&CHILD); }

/// Detiene ambos procesos incluso si el aprovisionamiento wgcf sigue activo.
/// No espera al mutex de la operación: cada worker comprueba la cancelación y
/// no puede registrar un proceso nuevo después de observar SHUTTING_DOWN.
pub fn shutdown() {
    SHUTTING_DOWN.store(true, Ordering::SeqCst);
    stop_child();
    stop_slot(&PROVISION_CHILD);
}

fn read_safe_diagnostic(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    let mut lines: Vec<&str> = raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            // Normaliza separadores para cubrir `private key`, `private_key`, etc.
            let compact = line.chars()
                .filter(|ch| ch.is_ascii_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>();
            ![
                "privatekey", "presharedkey", "accesstoken", "refreshtoken",
                "accountid", "clientsecret", "authorization", "bearer",
            ].iter().any(|secret_marker| compact.contains(secret_marker))
        })
        .collect();
    if lines.is_empty() { return None; }
    let start = lines.len().saturating_sub(6);
    let mut message = lines.drain(start..).collect::<Vec<_>>().join(" | ");
    if message.len() > 900 { message.truncate(900); message.push('…'); }
    Some(message)
}

fn run_hidden_with_timeout(
    executable: &Path,
    args: &[&str],
    work_dir: &Path,
    timeout: Duration,
    phase: &str,
) -> Result<(), String> {
    if SHUTTING_DOWN.load(Ordering::SeqCst) {
        return Err("El navegador se está cerrando; se canceló el aprovisionamiento WARP".into());
    }
    let stdout_path = work_dir.join("wgcf.stdout.log");
    let stderr_path = work_dir.join("wgcf.stderr.log");
    let stdout_file = std::fs::File::create(&stdout_path)
        .map_err(|error| format!("No se pudo crear el registro temporal de {phase}: {error}"))?;
    let stderr_file = std::fs::File::create(&stderr_path)
        .map_err(|error| format!("No se pudo crear el registro temporal de {phase}: {error}"))?;
    let child = Command::new(executable)
        .args(args)
        .current_dir(work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        .creation_flags(HIDE_WINDOW)
        .spawn()
        .map_err(|error| format!("No se pudo iniciar {phase}: {error}"))?;
    {
        let mut slot = PROVISION_CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            drop(slot);
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err("El navegador se está cerrando; se canceló el aprovisionamiento WARP".into());
        }
        *slot = Some(child);
    }

    let deadline = Instant::now() + timeout;
    loop {
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            stop_slot(&PROVISION_CHILD);
            return Err("El navegador se está cerrando; se canceló el aprovisionamiento WARP".into());
        }
        let wait_result = {
            let mut slot = PROVISION_CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match slot.as_mut() {
                Some(child) => child.try_wait(),
                None => return Err("El proceso de aprovisionamiento WARP fue detenido".into()),
            }
        };
        match wait_result {
            Ok(Some(status)) => {
                let _ = PROVISION_CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
                return if status.success() {
                    Ok(())
                } else {
                    let detail = read_safe_diagnostic(&stderr_path)
                        .or_else(|| read_safe_diagnostic(&stdout_path))
                        .map(|text| format!(". Detalle: {text}"))
                        .unwrap_or_default();
                    Err(format!("{phase} terminó sin éxito (código: {:?}){detail}", status.code()))
                };
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(150)),
            Ok(None) => {
                stop_slot(&PROVISION_CHILD);
                let detail = read_safe_diagnostic(&stderr_path)
                    .or_else(|| read_safe_diagnostic(&stdout_path))
                    .map(|text| format!(". Último detalle: {text}"))
                    .unwrap_or_default();
                return Err(format!("{phase} superó el tiempo límite de {} segundos; el proceso se detuvo{detail}", timeout.as_secs()));
            }
            Err(error) => {
                stop_slot(&PROVISION_CHILD);
                return Err(format!("No se pudo comprobar el estado de {phase}: {error}"));
            }
        }
    }
}

fn available_local_port() -> Result<u16, String> {
    for _ in 0..8 {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| error.to_string())?;
        let port = listener.local_addr().map_err(|error| error.to_string())?.port();
        drop(listener);
        if port != BLOCKED_ROUTE { return Ok(port); }
    }
    Err("No se pudo reservar un puerto local para el túnel".into())
}

#[repr(C)]
struct Blob { len: u32, data: *mut u8 }
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(i: *const Blob, d: *const u16, e: *const Blob, r: *const u8, p: *const u8, f: u32, o: *mut Blob) -> i32;
    fn CryptUnprotectData(i: *const Blob, d: *mut *mut u16, e: *const Blob, r: *const u8, p: *const u8, f: u32, o: *mut Blob) -> i32;
}
#[link(name = "kernel32")]
extern "system" { fn LocalFree(p: *mut u8) -> *mut u8; }

/// DPAPI: el perfil WireGuard queda cifrado para el usuario actual de Windows.
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    let input = Blob { len: data.len() as u32, data: data.as_ptr() as *mut u8 };
    let mut out = Blob { len: 0, data: std::ptr::null_mut() };
    use std::ptr::{null, null_mut};
    unsafe {
        let ok = if encrypt { CryptProtectData(&input, null(), null(), null(), null(), 1, &mut out) }
            else { CryptUnprotectData(&input, null_mut(), null(), null(), null(), 1, &mut out) };
        if ok == 0 { return None; }
        let value = std::slice::from_raw_parts(out.data, out.len as usize).to_vec();
        LocalFree(out.data);
        Some(value)
    }
}

fn values(conf: &str, key: &str) -> Vec<String> {
    conf.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case(key))
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn first(conf: &str, key: &str) -> Option<String> { values(conf, key).into_iter().next() }
fn required(conf: &str, key: &str) -> Result<String, String> {
    first(conf, key).ok_or_else(|| format!("Al perfil WARP le falta {key}"))
}

fn config(conf: &str, port: u16) -> Result<(Value, String), String> {
    let endpoint = required(conf, "Endpoint")?;
    let (raw_host, raw_port) = endpoint.rsplit_once(':').ok_or("Endpoint WireGuard no válido")?;
    let host = raw_host.trim_start_matches('[').trim_end_matches(']');
    let peer_port = raw_port.parse::<u16>().map_err(|_| "Puerto WireGuard no válido")?;
    let addresses: Vec<String> = values(conf, "Address").into_iter().map(|address| {
        if address.contains('/') { address } else if address.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv4()) { format!("{address}/32") } else { format!("{address}/128") }
    }).collect();
    if addresses.is_empty() { return Err("El perfil no contiene direcciones WireGuard".into()); }

    let allowed_ips = {
        let values = values(conf, "AllowedIPs");
        if values.is_empty() { vec!["0.0.0.0/0".to_string(), "::/0".to_string()] } else { values }
    };

    let dns_addresses: Vec<String> = values(conf, "DNS").into_iter()
        .filter(|value| value.parse::<IpAddr>().is_ok()).collect();
    let dns_v4 = dns_addresses.iter().find(|value| value.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv4())).cloned().unwrap_or_else(|| "1.1.1.1".into());
    // Bootstrap DNS: wgcf genera habitualmente engage.cloudflareclient.com:2408.
    // El endpoint se resuelve antes de levantar WireGuard, por lo que necesita
    // un resolver local explícito. El DNS normal de navegación sigue usando
    // tunnel4/tunnel6 con detour=wg y no sale directamente.
    let mut dns_servers = vec![
        json!({"type":"local", "tag":"local"}),
        json!({"type":"udp", "tag":"tunnel4", "server":dns_v4, "detour":"wg"}),
    ];
    if let Some(dns_v6) = dns_addresses.iter().find(|value| value.parse::<IpAddr>().is_ok_and(|ip| ip.is_ipv6())) {
        dns_servers.push(json!({"type":"udp", "tag":"tunnel6", "server":dns_v6, "detour":"wg"}));
    }

    let mut peer = json!({
        "address": host,
        "port": peer_port,
        "public_key": required(conf, "PublicKey")?,
        "allowed_ips": allowed_ips,
        "persistent_keepalive_interval": 25
    });
    if let Some(key) = first(conf, "PresharedKey") { peer["pre_shared_key"] = key.into(); }

    let route_strategy = if addresses.iter().any(|address| address.contains(':')) { "prefer_ipv4" } else { "ipv4_only" };
    let generated = json!({
        "log": {"disabled": true},
        "dns": {
            "servers": dns_servers,
            "final": "tunnel4",
            "strategy": route_strategy,
            "cache_capacity": 1024
        },
        "inbounds": [{"type":"mixed", "listen":"127.0.0.1", "listen_port":port}],
        "endpoints": [{
            "type":"wireguard",
            "tag":"wg",
            "system":false,
            "mtu":1280,
            "address":addresses,
            "private_key":required(conf, "PrivateKey")?,
            "domain_resolver":"local",
            "peers":[peer]
        }],
        "route": {
            "rules": [{"action":"resolve", "strategy":route_strategy}],
            "final":"wg",
            "default_domain_resolver":"tunnel4"
        }
    });
    Ok((generated, host.to_string()))
}

/// Provisiona una identidad WARP independiente para este perfil de Windows.
/// No se distribuye ni reutiliza la clave privada del autor de Fortune.
fn provision_profile(profile_file: &Path, data_dir: &Path) -> Result<(), String> {
    if profile_file.exists() { return Ok(()); }
    let executable = std::env::current_exe().ok()
        .and_then(|path| path.parent().map(|dir| dir.join("wgcf").join("wgcf.exe")))
        .ok_or("No se pudo localizar el aprovisionador WARP")?;
    if !executable.is_file() {
        return Err("Falta wgcf/wgcf.exe. Ejecuta el build-release.bat actualizado para incluir el aprovisionador WARP.".into());
    }

    let work = data_dir.join("warp-first-run");
    if work.exists() { std::fs::remove_dir_all(&work).map_err(|e| e.to_string())?; }
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let result = (|| -> Result<(), String> {
        run_hidden_with_timeout(&executable, &["register", "--accept-tos"], &work, Duration::from_secs(60), "el registro WARP")?;
        run_hidden_with_timeout(&executable, &["generate", "--keepalive=25"], &work, Duration::from_secs(30), "la generación del perfil WARP")?;

        let plain = std::fs::read(work.join("wgcf-profile.conf")).map_err(|_| "wgcf no generó wgcf-profile.conf".to_string())?;
        let text = String::from_utf8(plain).map_err(|_| "El perfil generado no es UTF-8 válido".to_string())?;
        config(&text, 1)?;
        let encrypted = dpapi(text.as_bytes(), true).ok_or("Windows no pudo proteger el perfil WARP con DPAPI")?;
        let temporary = profile_file.with_extension("bin.tmp");
        std::fs::write(&temporary, encrypted).map_err(|e| format!("No se pudo guardar el perfil WARP cifrado: {e}"))?;
        std::fs::rename(&temporary, profile_file).map_err(|e| {
            let _ = std::fs::remove_file(&temporary);
            format!("No se pudo finalizar el guardado del perfil WARP: {e}")
        })?;
        Ok(())
    })();

    // Elimina siempre la cuenta temporal y el .conf en texto claro, incluso
    // cuando wgcf falla o supera el límite de tiempo.
    let cleanup = std::fs::remove_dir_all(&work);
    match (result, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Ok(()), Err(error)) => Err(format!("El perfil se cifró, pero no se pudieron limpiar los archivos temporales: {error}")),
        (Err(error), Err(cleanup_error)) => Err(format!("{error}. Además, no se pudieron limpiar los archivos temporales: {cleanup_error}")),
        (Err(error), Ok(())) => Err(error),
    }
}

pub fn controller(data: PathBuf, out: impl Fn(String) + Clone + Send + 'static) -> impl Fn(&str) {
    let file = data.join("vpn.bin");
    move |cmd: &str| {
        let (file, data_dir, out) = (file.clone(), data.clone(), out.clone());
        let file_for_spawn_error = file.clone();
        let (cmd, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let (cmd, arg) = (cmd.to_string(), arg.to_string());
        let worker_out = out.clone();
        let spawn = thread::Builder::new().name("fortune-vpn-control".into()).spawn(move || {
            let _operation = OPERATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let send = |state: &str, server: &str, ip: &str, error: &str| worker_out(format!("setVpn({})",
                json!({"state":state, "server":server, "ip":ip, "error":error, "profile":file.exists()})));
            if SHUTTING_DOWN.load(Ordering::SeqCst) { return; }
            match cmd.as_str() {
                "import" => match config(&arg, 1).and_then(|_| dpapi(arg.as_bytes(), true).ok_or("No se pudo cifrar el perfil".into()))
                    .and_then(|encrypted| std::fs::write(&file, encrypted).map_err(|e| e.to_string())) {
                    Ok(()) => send("off", "", "", ""),
                    Err(error) => send("error", "", "", &error),
                },
                "disconnect" => {
                    send("disconnecting", "", "", "");
                    VPN_REQUESTED.store(false, Ordering::SeqCst);
                    stop_child();
                    proxy::route(0);
                    send("off", "", "", "");
                }
                "connect" => {
                    VPN_REQUESTED.store(true, Ordering::SeqCst);
                    send("connecting", "", "", "");
                    match connect(&file, &data_dir) {
                        Ok((server, ip)) => send("connected", &server, &ip, ""),
                        Err(error) => {
                            stop_child();
                            // La ruta se mantiene bloqueada: un fallo no deja escapar
                            // tráfico directamente mientras el usuario espera protección.
                            send("error", "", "", &error);
                        }
                    }
                }
                _ => {
                    let state = {
                        let mut slot = CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        match slot.as_mut() {
                            Some(child) => match child.try_wait() {
                                Ok(None) => Some(true),
                                Ok(Some(_)) => { slot.take(); Some(false) },
                                Err(_) => { slot.take(); Some(false) },
                            },
                            None => None,
                        }
                    };
                    match state {
                        Some(true) => worker_out("vpnKeep()".into()),
                        Some(false) => send("error", "", "", "El motor VPN se cerró; el tráfico protegido permanece bloqueado"),
                        None if VPN_REQUESTED.load(Ordering::SeqCst) => send("error", "", "", "La VPN no está conectada; el tráfico protegido permanece bloqueado. Desconéctala para volver a la conexión directa."),
                        None => send("off", "", "", ""),
                    }
                }
            }
        });
        if let Err(error) = spawn {
            out(format!("setVpn({})", json!({"state":"error", "server":"", "ip":"", "error":format!("No se pudo iniciar la tarea VPN: {error}"), "profile":file_for_spawn_error.exists()})));
        }
    }
}

fn connect(profile_file: &Path, data_dir: &Path) -> Result<(String, String), String> {
    // Desde que se solicita conectar, el proxy no vuelve a la ruta directa hasta
    // una desconexión explícita. Esto evita fugas durante provisión y arranque.
    proxy::route(BLOCKED_ROUTE);
    stop_child();
    connect_inner(profile_file, data_dir)
}

fn connect_inner(profile_file: &Path, data_dir: &Path) -> Result<(String, String), String> {
    provision_profile(profile_file, data_dir)?;
    let encrypted = std::fs::read(profile_file).map_err(|error| format!("No se pudo leer el perfil WARP: {error}"))?;
    let conf_bytes = dpapi(&encrypted, false).ok_or("No se pudo descifrar el perfil WARP de este usuario")?;
    let conf = String::from_utf8(conf_bytes).map_err(|_| "El perfil WARP descifrado no es UTF-8 válido")?;

    let port = available_local_port()?;
    let (configuration, endpoint) = config(&conf, port)?;
    let executable = std::env::current_exe().ok()
        .and_then(|path| path.parent().map(|dir| dir.join("sing-box").join("sing-box.exe")))
        .ok_or("No se pudo localizar sing-box")?;
    if !executable.is_file() { return Err(format!("No se encontró el motor VPN: {}", executable.display())); }

    if SHUTTING_DOWN.load(Ordering::SeqCst) {
        return Err("El navegador se está cerrando; no se iniciará sing-box".into());
    }
    let singbox_log = data_dir.join("vpn-sing-box-startup.log");
    let _ = std::fs::remove_file(&singbox_log);
    let singbox_stderr = std::fs::File::create(&singbox_log)
        .map_err(|e| format!("No se pudo preparar el registro temporal de sing-box: {e}"))?;
    let mut child = Command::new(&executable)
        .args(["run", "-c", "stdin"])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::from(singbox_stderr))
        .creation_flags(HIDE_WINDOW)
        .spawn().map_err(|e| format!("No se pudo iniciar sing-box: {e}"))?;
    let write_result = match child.stdin.take() {
        Some(mut input) => input.write_all(configuration.to_string().as_bytes())
            .map_err(|error| format!("No se pudo entregar la configuración a sing-box: {error}")),
        None => Err("No se pudo abrir stdin de sing-box".into()),
    };
    if let Err(error) = write_result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    {
        let mut slot = CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            drop(slot);
            let _ = child.kill();
            let _ = child.wait();
            return Err("El navegador se está cerrando; sing-box no se mantendrá activo".into());
        }
        *slot = Some(child);
    }
    proxy::route(port);

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).ok())
        .timeout_global(Some(Duration::from_secs(2)))
        .build().into();
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut last_error = String::from("El túnel todavía no responde");
    while Instant::now() < deadline {
        if SHUTTING_DOWN.load(Ordering::SeqCst) {
            return Err("El navegador se está cerrando; se canceló la comprobación de WARP".into());
        }
        let alive = CHILD.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if !alive {
            let detail = read_safe_diagnostic(&singbox_log)
                .map(|text| format!(". sing-box: {text}"))
                .unwrap_or_default();
            return Err(format!("El motor sing-box terminó durante el inicio{detail}"));
        }
        match agent.get(WARP_TRACE).call() {
            Ok(mut response) => {
                let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
                let field = |name: &str| text.lines().find_map(|line| line.strip_prefix(&format!("{name}="))).map(str::trim).filter(|v| !v.is_empty());
                if let Some(ip) = field("ip") {
                    let warp = field("warp").unwrap_or("");
                    if warp != "on" && warp != "plus" {
                        last_error = "Cloudflare no confirmó que WARP esté activo".into();
                    } else {
                        let country = field("loc").unwrap_or("País no identificado");
                        let colo = field("colo").unwrap_or("POP desconocido");
                        let _ = std::fs::remove_file(&singbox_log);
                        return Ok((format!("{country} · POP {colo}"), ip.to_string()));
                    }
                } else {
                    last_error = "Cloudflare no devolvió una IP pública válida".into();
                }
            }
            Err(error) => last_error = error.to_string(),
        }
        thread::sleep(Duration::from_millis(250));
    }
    let detail = read_safe_diagnostic(&singbox_log)
        .map(|text| format!(" Diagnóstico sing-box: {text}."))
        .unwrap_or_default();
    Err(format!("WARP no pudo completar la comprobación en 12 segundos. El tráfico protegido permanece bloqueado hasta que desconectes la VPN. {last_error}.{detail}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_CONF: &str = "[Interface]\nPrivateKey = test-private\nAddress = 172.16.0.2/32, 2606:4700:110::2/128\nDNS = 1.1.1.1, 2606:4700:4700::1111\nMTU = 1280\n[Peer]\nPublicKey = test-public\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = 162.159.192.1:2408\n";

    #[test]
    fn conserva_ipv4_ipv6_y_dos_dns() {
        let (value, endpoint) = config(TEST_CONF, 12345).unwrap();
        assert_eq!(endpoint, "162.159.192.1");
        let addresses = value["endpoints"][0]["address"].as_array().unwrap();
        assert_eq!(addresses.len(), 2);
        assert_eq!(value["endpoints"][0]["peers"][0]["allowed_ips"].as_array().unwrap().len(), 2);
        let servers = value["dns"]["servers"].as_array().unwrap();
        assert!(servers.iter().any(|server| server["tag"] == "tunnel4" && server["server"] == "1.1.1.1"));
        assert!(servers.iter().any(|server| server["tag"] == "tunnel6" && server["server"] == "2606:4700:4700::1111"));
    }

    #[test]
    fn define_resolvedor_bootstrap_para_endpoint_warp_con_host() {
        let conf = TEST_CONF.replace("162.159.192.1:2408", "engage.cloudflareclient.com:2408");
        let (value, endpoint) = config(&conf, 12345).unwrap();
        assert_eq!(endpoint, "engage.cloudflareclient.com");
        let servers = value["dns"]["servers"].as_array().unwrap();
        assert!(servers.iter().any(|server| server["tag"] == "local" && server["type"] == "local"));
        assert_eq!(value["endpoints"][0]["domain_resolver"], "local");
        assert_eq!(value["dns"]["final"], "tunnel4");
    }

    #[test]
    fn rechaza_perfil_sin_clave_privada() {
        let error = config("[Interface]\nAddress = 10.0.0.2/32\n[Peer]\nEndpoint = 1.1.1.1:2408\nPublicKey = a\n", 123).unwrap_err();
        assert!(error.contains("PrivateKey"));
    }
}
