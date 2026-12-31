# Fortune Browser 0.9.8 — Integración de Proton VPN

Esta rama parte de la versión 0.9.8 publicada en el repositorio de Fortune Browser. El cambio sustituye el motor experimental WARP/sing-box/wgcf por la extensión oficial de Proton VPN.

## Alcance

- Elimina el módulo Rust `codigo/src/vpn.rs` y la lógica de control de WARP.
- Elimina el aprovisionador wgcf y cualquier empaquetado de sing-box.
- Compila la extensión oficial Proton VPN para Chromium desde el commit fijado `f0399240263d523b9829b153332a92422b6869c8`.
- Instala la extensión unpacked desde `extensions/proton` mediante las opciones de extensiones de Wry/WebView2.
- Mantiene la instancia de WebView2 y el perfil compartido de Fortune.
- Mantiene intactos los módulos de WhatsApp Rust, su JavaScript/WASM, el bridge y su persistencia. El tráfico originado fuera de WebView2 no está cubierto por Proton.

## Compatibilidad y limitaciones que deben probarse

Wry 0.58.2 expone `with_browser_extensions_enabled` y `with_extensions_path` en Windows. WebView2 requiere Runtime 120.0.2210.55 o posterior para habilitar extensiones. Esto permite cargar una extensión unpacked, pero no garantiza por sí solo que todas las APIs utilizadas por Proton VPN (en particular proxy, autenticación, Service Worker y permisos) funcionen exactamente igual que en Chrome o Edge.

El botón de Fortune abre la página popup de la extensión como una pestaña interna. Deben probarse el inicio de sesión, Quick Connect, selección de país, persistencia de sesión, desconexión y verificación de IP/DNS. No se debe mostrar «conectado» si la extensión no confirma la conexión.

## Compilación local

Ejecutar `build-release.bat` en Windows con Node.js 22, Git, Corepack/pnpm y Rust/MSVC. El script descarga la revisión fijada de Proton VPN, ejecuta `pnpm install --frozen-lockfile` y `pnpm build`, compila Fortune y prepara el paquete portable.

## Compilación GitHub Actions

El workflow descarga el mismo commit de Proton VPN, compila la extensión y la copia a `extensions/proton` dentro del artefacto portable.

## WhatsApp Rust

No modificar `codigo/src/wa.rs`, `codigo/src/media.rs`, el contenido de `wa/`, ni los archivos fuente y bundle de `codigo/web` como parte de esta integración. Sus conexiones externas son independientes de la extensión y quedan fuera del túnel VPN.
