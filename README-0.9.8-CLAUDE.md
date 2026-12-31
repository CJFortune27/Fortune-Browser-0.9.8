# Fortune Browser 0.9.8 — estabilización WARP y perfiles locales

Este paquete parte de Fortune Browser 0.9.7. Los cambios de esta iteración se concentran en corregir el arranque automático de WARP y dar propósito funcional a los perfiles locales. No reemplazar WhatsApp Rust, su bridge ni su WASM.

## 1. Cambios ya aplicados

### `codigo/src/vpn.rs`
- Añade un servidor DNS `local` explícito para resolver el hostname del endpoint WireGuard generado por `wgcf` (habitualmente `engage.cloudflareclient.com:2408`).
- Mantiene DNS de navegación por los servidores `tunnel4`/`tunnel6` con `detour: "wg"`; el resolvedor local es únicamente bootstrap del endpoint.
- Registra diagnósticos temporales de `wgcf` y `sing-box` y expone errores más útiles, filtrando líneas que parezcan contener claves, tokens o credenciales.
- Mantiene timeout, cancelación y cierre de procesos existentes.
- Añade una prueba de configuración para endpoint de dominio.

**No hace falta importar el `.conf` compartido por el autor para el flujo normal.** Si `vpn.bin` no existe, Fortune ejecuta `wgcf register --accept-tos` y `wgcf generate --keepalive=25`, cifra el perfil individual con DPAPI y lo guarda en `%LOCALAPPDATA%\Fortune\vpn.bin`. En conexiones siguientes reutiliza el perfil protegido. No incluir claves privadas ni perfiles personales en este repositorio.

El `.conf` que se compartió durante el desarrollo contiene una clave privada. Se excluye deliberadamente del paquete. No reutilizar una misma identidad WireGuard entre testers.

### `codigo/src/ui.html`
- Explica que la primera conexión WARP se aprovisiona automáticamente; no pide importar manualmente un `.conf`.
- Presenta el estado de error como conexión fallida con tráfico bloqueado, muestra el diagnóstico comunicado por Rust y ofrece desconectar para recuperar la conexión directa.
- Gestiona el cambio de perfiles y refresca la foto cuando se reemplaza, incluso si el archivo tiene el mismo tamaño que el anterior.
- Añade una lista visual de perfiles locales y acciones crear/usar/editar/cerrar perfil.

### `codigo/src/main.rs`
- Añade `ProfileStore` con `profiles.json`, IDs `profile-N` y fotografías WebP en `profiles/`.
- Migra el perfil único anterior (`profile_name` y `profile-avatar.webp`) a `profile-1` sin cambiar la carpeta WebView2 ni borrar cookies, historial, favoritos o sesión de WhatsApp.
- Conserva una copia `.corrupt.bak` antes de reconstruir un `profiles.json` ilegible por formato.
- Repara `next_id` usando los IDs existentes para evitar colisiones.
- Usa el perfil activo para generar la bienvenida de nuevas pestañas.
- La ruta `fortune://localhost/profile-avatar/profile-N` valida el identificador y no permite traversal de rutas.
- La ruta de avatar se captura por separado en el callback del protocolo `fortune`; no mueve `data_dir` fuera de `run()`.
- Añade pruebas de migración, recuperación de JSON corrupto, secuencia de IDs y bienvenida personalizada.

### `codigo/src/newtab.html`
- Saluda al usuario con `Hola, {nombre}` cuando existe un perfil activo.
- Mantiene la composición y búsqueda actuales; el nombre se inserta mediante `textContent`/datos JSON, no como HTML ejecutable.
- Añade un distintivo compacto sin desenfoques ni animaciones continuas.

### Versiones y documentación
- Cargo, host-tests, npm y lockfiles actualizados a `0.9.8` sin actualizar dependencias.
- `LEEME.txt` contiene instrucciones breves de uso y migración.
- Este README describe las modificaciones para revisión/compilación.

## 2. Semántica de perfiles: limitación deliberada

Estos perfiles son **identidades locales de presentación**: nombre, fotografía, avatar y bienvenida. Permiten crear, editar, cambiar y cerrar la identidad activa.

No son perfiles Chromium/WebView2 aislados. Todos comparten el mismo `WebContext` y la misma carpeta `%LOCALAPPDATA%\Fortune\perfil`; por tanto, cookies, historial, marcadores, extensiones y sesión de WhatsApp se comparten. Esta decisión evita duplicar almacenamiento o romper las sesiones existentes. La UI lo comunica expresamente.

La opción de inicio de sesión Google sigue deshabilitada hasta configurar un cliente OAuth de escritorio real; no simular autenticación con un nombre local.

## 3. Sobre WARP y el error anterior

El perfil generado por `wgcf` suele declarar el endpoint como hostname. sing-box necesita resolverlo antes de que WireGuard pueda levantar el túnel. En la configuración anterior se indicaba `domain_resolver: "local"`, pero no había un DNS server con el tag `local`. Ahora se define `{"type":"local","tag":"local"}`.

El resolvedor bootstrap local no se utiliza como DNS general de navegación. Las consultas DNS del navegador siguen configuradas hacia `tunnel4`/`tunnel6` a través de `wg`.

WARP es el servicio de Cloudflare; `wgcf` es un aprovisionador comunitario no oficial. El registro por dispositivo puede depender de disponibilidad regional, reglas de servicio y conectividad. No se promete selección de país: Fortune muestra país/POP detectados por Cloudflare, no una ubicación elegible.

## 4. Archivos que Claude debe revisar antes de compilar

| Archivo | Revisión solicitada |
|---|---|
| `codigo/src/vpn.rs` | Tipos de JSON de sing-box 1.14.11, bootstrap DNS, logs seguros, timeout/cierre de procesos y prueba de endpoint hostname. |
| `codigo/src/main.rs` | Borrow checker de `ProfileStore`, callback `move` de protocolo `fortune`, IPC y pruebas nuevas. |
| `codigo/src/ui.html` | Sintaxis de `renderProfile`, handlers, cache-busting y estado de error VPN. |
| `codigo/src/newtab.html` | CSS y saludo con `CONFIG.profileName`. |
| `codigo/Cargo.toml` + `codigo/Cargo.lock` | Coherencia de versión y `--locked`; no actualizar dependencias. |
| `codigo/host-tests/Cargo.toml` + lock | Versión y pruebas existentes. |
| `codigo/web/package.json` + lock | Solo sincronía de versión; no se cambió la integración WA. |
| `.github/workflows/build-windows.yml` | Compilación Windows x64 y empaquetado portátil. |
| `build-release.bat` | Pipeline local en Windows. |

No hacer refactor masivo. No editar ni reemplazar `codigo/web/wa.js`, `wa/wa.js` ni `wa/wa.wasm` en esta iteración.

## 5. Validación requerida en Windows/GitHub Actions

1. `cargo fmt --all -- --check` en `codigo` y `codigo/host-tests`.
2. `cargo test --locked` en `codigo/host-tests`.
3. `cargo test --locked` en `codigo` (incluye pruebas Windows de `vpn.rs` y `main.rs`).
4. `cargo build --release --locked --target x86_64-pc-windows-msvc`.
5. Confirmar que `wgcf.exe`, `sing-box.exe`, `WebView2Loader.dll`, `wa/wa.js`, `wa/wa.wasm` y listas se empaquetan junto a `FortuneBrowser.exe`.
6. Instalar/extraer en un Windows limpio sin `vpn.bin`: activar WARP y revisar primera inscripción.
7. Probar segunda conexión con `vpn.bin` ya creado, sin volver a importar `.conf`.
8. Probar DNS cuando endpoint sea hostname y cuando sea IP.
9. Probar desconexión voluntaria y fallo del motor: VPN activa no debe caer silenciosamente a ruta directa; desconectar debe recuperar Internet.
10. Probar perfil legado, crear perfil nuevo, cambiar, editar nombre/foto, cerrar perfil y reiniciar.
11. Confirmar que todos los perfiles siguen compartiendo WebView2/cookies/WhatsApp, sin borrar ni migrar el almacén existente.
12. Medir RAM bajo `medicion/medir-ram.ps1`; comparar la misma carga antes/después.

## 6. Límites de validación de este paquete

El entorno de preparación no dispone de Cargo/MSVC ni puede ejecutar WebView2, por lo que no se afirma compilación ni prueba real de WARP. Las comprobaciones de JavaScript/HTML y de estructura del ZIP se ejecutaron localmente; Claude/GitHub Actions debe verificar los tipos y el borrow checker con Windows MSVC.

Si falla la compilación, corregir únicamente los errores señalados por Cargo y conservar la arquitectura y datos existentes. No sustituir `wgcf`, sing-box, WhatsApp Rust, bridge ni WASM por otra implementación.
