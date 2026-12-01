# Wallpaper Engine para Windows

Aplicación de escritorio en Rust para usar imágenes y animaciones como fondo detrás de los iconos. La integración con Explorer está aislada del renderizado y de la biblioteca de medios.

## Requisitos de compilación

Windows 10 u 11 de 64 bits, Rust estable con el target `x86_64-pc-windows-msvc`, Visual Studio Build Tools con «Desarrollo para el escritorio con C++» y Windows SDK. La validación visual requiere una sesión interactiva con Explorer. Para vídeo instala GStreamer MSVC x86_64 (runtime y desarrollo, misma versión), añade su carpeta `bin` al `PATH` y apunta `PKG_CONFIG_PATH` a `lib/pkgconfig` de esa instalación. Verifica `pkg-config --modversion gstreamer-1.0 gstreamer-app-1.0 gstreamer-video-1.0`. Instala los plugins para el códec de tus archivos. Las dependencias Rust quedan fijadas en `Cargo.lock`.

## Compilación y pruebas

Desde la raíz del repositorio en PowerShell:

```powershell
cargo build --locked -p wallpaper
cargo run --locked -p wallpaper -- "C:\ruta\fondo.jpg"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Componentes

`apps/wallpaper` coordina el ciclo de vida. Los crates `core`, `media`, `platform`, `render` y `ui` separan el modelo, la decodificación, el sistema operativo, la presentación y la configuración.

## Reproducir un fondo

Abre un PNG, JPEG, GIF, MP4 o WebM indicando su ruta. El vídeo se reproduce silenciado y en bucle. La vista previa admite los mismos formatos. Se encuadra en el monitor primario con recorte centrado. Deja el proceso abierto mientras quieras ver el fondo. Pulsa Ctrl+C en su consola para salir. Si quieres probar la imagen y el renderizador en una ventana normal, usa:

```powershell
cargo run --locked -p wallpaper -- --preview "C:\ruta\fondo.png"
```

El programa conserva la imagen decodificada para reconstruir el fondo si Explorer recrea su ventana. Cuando la imagen queda visible, el renderizador espera a un cambio de tamaño o a que Windows pida otro dibujo. La integración WorkerW utiliza una jerarquía interna de Explorer cuya disposición cambia entre versiones de Windows.

### Comprobación en un escritorio real

1. Abre un PNG o JPEG con colores reconocibles en una sesión interactiva de Windows.
2. Comprueba que el fondo cubre el monitor, que los iconos responden al doble clic y se pueden arrastrar y que se abre el menú contextual del escritorio.
3. Pulsa Win+D dos veces. Confirma que vuelve a verse la misma imagen y que al cambiar el tamaño de la vista previa se mantiene el encuadre.
4. En una sesión de prueba, reinicia Explorador de Windows desde el Administrador de tareas. Espera a que se restauren los iconos y el fondo animado.
5. Sal con Ctrl+C y comprueba que Windows muestra de nuevo el fondo anterior.

### Vídeo y GIF

```powershell
cargo run --locked -p wallpaper -- --preview "C:\ruta\animacion.gif"
cargo run --locked -p wallpaper -- "C:\ruta\fondo.webm"
```

Para comprobar un archivo con GStreamer fuera de la aplicación, ejecuta `gst-discoverer-1.0 "C:\ruta\fondo.mp4"`. MP4 y WebM son contenedores; este proyecto comprueba H.264 en MP4 y VP9 en WebM. La reproducción de otros códecs depende de los plugins disponibles. En este equipo hay un entorno local de desarrollo: carga `. .\.tools\env.ps1` y `. .\.tools\gstreamer\env.ps1` antes de usar Cargo o de lanzar el ejecutable. En otra instalación de Windows sigue los requisitos de compilación anteriores.

## Varios monitores

Lista los identificadores en la primera columna con `cargo run --locked -p wallpaper -- --list-monitors`. El modo extendido decodifica una sola escena y proyecta una región de ella en cada pantalla, incluidas pantallas con coordenadas negativas. Para usar archivos distintos, repite el argumento de monitor.

```powershell
cargo run --locked -p wallpaper -- --span "C:\ruta\paisaje.mp4"
cargo run --locked -p wallpaper -- --monitor "<ID A>" "C:\ruta\imagen.jpg" --monitor "<ID B>" "C:\ruta\animacion.gif"
```

