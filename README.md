# Wallpaper Engine para Windows

Aplicación de escritorio en Rust para usar imágenes y animaciones como fondo detrás de los iconos. La integración con Explorer está aislada del renderizado y de la biblioteca de medios.

## Requisitos de compilación

Windows 10 u 11 de 64 bits, Rust estable con el target `x86_64-pc-windows-msvc`, Visual Studio Build Tools con «Desarrollo para el escritorio con C++» y Windows SDK. La validación visual requiere una sesión interactiva con Explorer. Las dependencias Rust quedan fijadas en `Cargo.lock`.

## Compilación y pruebas

Desde la raíz del repositorio en PowerShell:

```powershell
cargo build --locked -p wallpaper
cargo run --locked -p wallpaper
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Componentes

`apps/wallpaper` coordina el ciclo de vida. Los crates `core`, `media`, `platform`, `render` y `ui` separan el modelo, la decodificación, el sistema operativo, la presentación y la configuración.

El hito inicial contiene la estructura del workspace. Las instrucciones de uso de cada función se añaden en su rama.
