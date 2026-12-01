# Wallpaper Engine para Windows

Aplicación en Rust para mostrar una imagen, un GIF animado o un vídeo en bucle detrás de los iconos de Windows. Puedes asignar un archivo distinto a cada monitor o extender un único fondo por todas las pantallas. Admite PNG, JPEG, GIF, MP4 y WebM. El vídeo se reproduce sin sonido.

## Poner el primer fondo

1. Abre `wallpaper.exe`. En **Biblioteca**, pulsa **Añadir archivos…** y selecciona uno o varios archivos locales. Para empezar con un vídeo incluido en el repositorio, elige `crates\media\tests\fixtures\sample-h264.mp4`.
2. Selecciona el archivo en **Mis fondos**. **Previsualizar** abre una ventana que puedes cerrar sin interrumpir el fondo activo.
3. En **Pantallas**, elige **Por monitor** y selecciona la pantalla, o elige **Extendido**. Pulsa **Usar fondo seleccionado**. Para asignar varios archivos, repite este paso en cada monitor.
4. Pulsa **Aplicar cambios** y espera el mensaje **Cambios aplicados.** Ya puedes cerrar la biblioteca. En el menú del icono de bandeja encontrarás **Cambiar fondo…**, **Pausar** o **Reanudar**, y **Salir**.

**Desasignar** retira el fondo de la pantalla elegida. **Quitar de la biblioteca** retira el archivo del catálogo y sus asignaciones, y conserva el original en disco. Confirma los cambios con **Aplicar cambios**.

## Requisitos y compilación

Para ejecutar la aplicación necesitas Windows 10 u 11 x64, una sesión con el escritorio de Explorer, un adaptador gráfico compatible con wgpu y el runtime de GStreamer MSVC x86_64. Incluye los plugins para los códecs que utilices. Las pruebas del proyecto reproducen H.264 en MP4 y VP9 en WebM. Mantén la carpeta `bin` del runtime en el `PATH` para poder abrir el ejecutable desde Explorer. [Instalación oficial de GStreamer en Windows](https://gstreamer.freedesktop.org/documentation/installing/on-windows.html)

Para compilar desde el código fuente, instala Rust estable para `x86_64-pc-windows-msvc`, Visual Studio Build Tools con la carga **Desarrollo para el escritorio con C++** y Windows SDK. Instala también el paquete de desarrollo de GStreamer de la misma versión y arquitectura que el runtime, y un `pkg-config` accesible desde PowerShell. El workspace usa la edición 2024 de Rust y fija las dependencias en `Cargo.lock`.

Desde la raíz del repositorio, abre PowerShell para desarrolladores de Visual Studio en x64. Ajusta `$gstRoot` a tu instalación y ejecuta lo siguiente.

```powershell
$gstRoot = 'C:\gstreamer\1.0\msvc_x86_64'
$env:Path = "$gstRoot\bin;$env:Path"
$env:PKG_CONFIG_PATH = "$gstRoot\lib\pkgconfig;$env:PKG_CONFIG_PATH"
pkg-config --modversion gstreamer-1.0 gstreamer-app-1.0 gstreamer-video-1.0
cargo build --release --locked -p wallpaper
cargo run --release --locked -p wallpaper
```

Cargo deja el ejecutable en `target\release\wallpaper.exe` por defecto. Para probar la instalación con el clip incluido sin cambiar el escritorio, ejecuta `cargo run --release --locked -p wallpaper -- --preview .\crates\media\tests\fixtures\sample-h264.mp4`.

En la copia de desarrollo preparada en este equipo, puedes abrir `.tools\Wallpaper Engine.lnk` directamente. Para recompilar aquí con las herramientas locales, activa primero `. .\.tools\env.ps1` y `. .\.tools\gstreamer\env.ps1` en PowerShell. Estos archivos son locales al equipo.

## Línea de comandos

Los ejemplos se ejecutan desde la raíz con el binario de compilación estándar. Sustituye las rutas de medios y los identificadores por los de tu equipo.

```powershell
.\target\release\wallpaper.exe --help | Out-Host
.\target\release\wallpaper.exe --list-monitors | Out-Host
.\target\release\wallpaper.exe "C:\Fondos\bosque.jpg"
.\target\release\wallpaper.exe --preview "C:\Fondos\lluvia.gif"
.\target\release\wallpaper.exe --monitor "<ID A>" "C:\Fondos\mar.webm" --monitor "<ID B>" "C:\Fondos\bosque.png"
.\target\release\wallpaper.exe --span "C:\Fondos\panorama.mp4"
.\target\release\wallpaper.exe --background
```

Usa la primera columna de `--list-monitors` como identificador, entre comillas. Una ruta sola coloca el fondo en el monitor principal. `--preview` abre una ventana independiente. `--background` restaura las asignaciones guardadas y queda en la bandeja. Si falta configurar un fondo o hay un problema al restaurarlo, abre la biblioteca para resolverlo. Para finalizar, usa **Salir** en la bandeja o pulsa Ctrl+C si ejecutaste el programa en su consola.

## Preferencias y archivos locales

En **Preferencias** puedes ajustar el límite de presentación entre 1 y 120 FPS y la calidad entre 25 y 100 %. Los valores iniciales son 30 FPS y 100 %. El límite de FPS controla cuándo se presenta el siguiente cuadro. La calidad controla las dimensiones de la textura que se envía a la GPU. Al 50 % en cada eje, una imagen con dimensiones pares transfiere una cuarta parte de los píxeles.

La pausa automática por pantalla completa afecta a los monitores cubiertos por la ventana en primer plano. En modo extendido, las pantallas comparten decodificador y reloj. Mientras una siga visible, continúa la reproducción. El umbral inicial de batería es 20 % y se aplica durante la descarga. Puedes cambiar o desactivar ambas opciones. La pausa manual de la bandeja se mantiene hasta que pulses **Reanudar**.

El catálogo, las asignaciones y las preferencias se guardan en `%LOCALAPPDATA%\WallpaperEngine\config.json`. El catálogo almacena las rutas de los originales. Si una unidad vuelve a conectarse, **Reintentar fondo** permite recuperar una asignación pendiente. Si moviste el archivo, añade su nueva ruta, vuelve a asignarlo y aplica los cambios.

**Iniciar Wallpaper Engine al entrar en Windows** crea `Wallpaper Engine (Rust).lnk` en la carpeta **Inicio** de tu usuario. El acceso directo abre ese ejecutable con `--background`. Al desactivar la opción y aplicar los cambios, la aplicación retira el acceso directo.

## Pruebas

Con las dependencias de compilación y los plugins instalados, ejecuta estas comprobaciones desde la raíz.

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

La suite normal de Windows incluye los clips `sample-h264.mp4` y `sample-vp9.webm`, de seis cuadros a 5 FPS. Comprueba la pausa, la reanudación, el retorno al primer cuadro y los errores de códec. Puedes ejecutar esas pruebas con `cargo test --locked -p wallpaper-media --test video_playback`. Dos muestras adicionales comprueban que las fotos de cámara con orientación EXIF y los vídeos con píxeles no cuadrados se muestran en la proporción correcta. [Archivos de prueba](crates/media/tests/fixtures) · [Pruebas de reproducción](crates/media/tests/video_playback.rs)

En una sesión de Windows con Explorer y adaptador gráfico, ejecuta además las pruebas interactivas. Enumeran los monitores reales, consultan la actividad del sistema y dibujan y redimensionan la ventana de ajustes.

```powershell
cargo test --workspace --locked -- --ignored --test-threads=1 --nocapture
```

El informe recoge las comprobaciones en escritorio real y los escenarios que requieren verificación manual, como interactuar con los iconos y observar el fondo al reiniciar Explorer. [Verificación en Windows](docs/verificacion.md)

## Arquitectura

| Componente | Responsabilidad y decisión de diseño |
| --- | --- |
| `apps/wallpaper` | Coordina el bucle de eventos de winit, las ventanas y la reproducción. Al aplicar o previsualizar un fondo, prepara los medios en otro hilo para que la biblioteca siga respondiendo. |
| `crates/core` | Define el catálogo, las asignaciones y los ajustes. Usa serde para leer y escribir JSON, valida la configuración y reemplaza el archivo de forma atómica. |
| `crates/media` | Entrega cuadros RGBA y sus tiempos. Usa `image` para fotos y GIF, y GStreamer para el reloj y la decodificación de vídeo. Una cola de dos cuadros limita la acumulación si el renderizador va más despacio. |
| `crates/render` | Dibuja con wgpu y un shader WGSL. Reutiliza la textura si se mantienen las dimensiones. Para el fondo extendido calcula el recorte de cada monitor sobre un mismo escritorio virtual, incluidas las coordenadas negativas. |
| `crates/platform` | Encapsula Win32 para descubrir el anfitrión de Explorer, enumerar monitores, leer el estado de energía, mostrar la bandeja y gestionar el inicio de sesión. |
| `crates/ui` | Implementa la biblioteca y las preferencias con egui. En Windows, el selector de archivos se ejecuta en un proceso separado para que las extensiones de Explorer no interfieran con la reproducción. Los cambios permanecen en borrador hasta que se aplican. |

El fondo se coloca en la jerarquía `Progman`/`WorkerW` de Explorer para que los iconos sigan recibiendo los clics. El motor comprueba si Explorer ha recreado el anfitrión y vuelve a asociar sus propias ventanas. Esta jerarquía es interna de Windows y su comportamiento puede variar entre versiones.

Una imagen estática conserva su textura y se redibuja ante eventos como un cambio de tamaño. Para dar soporte a Linux o macOS hay que implementar otro anfitrión de escritorio en `platform` y conectarlo al bucle de ventanas. Un futuro motor HTML/JS podría producir cuadros para `render`, y los shaders interactivos necesitarían recibir tiempo y entrada. Un catálogo de plugins o workshop podría entregar rutas locales a `core` y reutilizar el flujo de asignación actual.
