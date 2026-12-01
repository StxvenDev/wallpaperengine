# Verificación en Windows

## v0.1.0-rc.2 · Cierre al aplicar un vídeo

En la candidata anterior, Windows registró una excepción de acceso a memoria al pulsar **Aplicar cambios**. La pila del hilo que falló mostraba a `gstwasapi2.dll` intentando crear una salida de audio. En ese proceso estaba cargada una versión antigua de la biblioteca de C++ de Office tras la selección de archivos. El vídeo estaba configurado para reproducirse en silencio, pero GStreamer todavía podía intentar inicializar el dispositivo.

El reproductor ahora descarta el audio desde que crea la canalización. El selector nativo se abre en un proceso separado para que las extensiones de Explorer que use el diálogo queden fuera del reproductor.

Con el ejecutable release y perfiles temporales, se añadió un MP4 con vídeo H.264 y audio AAC usando el selector real. Se aplicó sobre un PNG que ya estaba activo, se comprobó el nuevo fondo en el escritorio y se leyó la asignación guardada. En otra sesión se añadieron el MP4 y un PNG al catálogo sin asignarlos. En ambos casos el proceso siguió vivo después de aplicar y salió normalmente desde la bandeja.

Las 53 pruebas del workspace pasaron en Windows 10, incluidas las de escritorio. El formato y Clippy con advertencias tratadas como errores también pasaron. El SHA-256 del ejecutable comprobado es `4e231c1ca9418da1a25f67e0f2376bdffa4b0e6ba9d24b99614f242dc7d255bd`.

## v0.1.0-rc.1 · Validación inicial

La sesión de prueba usó Windows 10 x64 (compilación 19045), Explorer y dos monitores en modo extendido. El principal medía 1366 × 768 en (0, 0) y el segundo, 1920 × 1080 en (1366, −139). El workspace se compiló con Rust 1.100.1 y se usó GStreamer 1.28.9.

### Repetir las comprobaciones

Prepara el entorno de compilación y ejecuta estas órdenes desde la raíz. [Requisitos y compilación](../README.md#requisitos-y-compilación)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked -- --include-ignored
cargo build --release --locked -p wallpaper
```

La tercera orden incluye las pruebas que requieren Explorer y un adaptador gráfico. En el equipo de validación también se usó `--offline` para reutilizar las dependencias fijadas por el lockfile.

### Comprobaciones por fase

| Fase | Integración en `main` | Cómo probarla |
| --- | --- | --- |
| 1 · Imagen detrás de los iconos | `116c7a1` | Ejecuta `cargo run --locked -p wallpaper -- "C:\Fondos\foto.png"` con un PNG o JPEG local. |
| 2 · GIF y vídeo | `ee35ed6` | Ejecuta `cargo run --locked -p wallpaper -- --preview "C:\Fondos\video.mp4"` con un MP4, un WebM y un GIF. La candidata incluye clips de prueba. Las pruebas comparan cuadros y tiempos, ejercitan la pausa y detectan el retorno al primer cuadro. |
| 3 · Varios monitores | `0a136e8` | Usa `--list-monitors`, prueba dos asignaciones con `--monitor ID archivo` y después un vídeo con `--span archivo`. |
| 4 · Biblioteca, bandeja e inicio de sesión | `239c2c4`, `b2a37fa`, `59071b8` | Añade un archivo, previsualízalo, aplica, cierra la biblioteca y vuelve a abrirla desde la bandeja. Reinicia la aplicación para comprobar la restauración. |
| 5 · Pausa y recursos | `d72fe02`, `5aa99d3` | Prueba **Pausar** y **Reanudar** con un vídeo y cambia el límite de FPS y la calidad en **Preferencias**. |

Las **50 pruebas** del workspace pasaron, incluidas las tres que acceden a la sesión de Windows. Formato, Clippy con advertencias tratadas como errores y la compilación optimizada terminaron con código 0. Las regresiones incluyen la orientación EXIF de una foto, el encuadre de vídeo con píxeles no cuadrados y un único repintado de la textura retenida al cambiar la geometría bajo pausa automática.

El SHA-256 del ejecutable probado en esta máquina es `f633f826eb7b45f80329a87c9d3d3da813ed633f764e9badfaf15a817abb773f`.

### Consumo observado en este equipo

Se usó un PNG de 1280 × 720 y un MP4 H.264 de la misma resolución a 30 FPS. Cada estado tuvo 18 segundos de estabilización y aproximadamente 5 segundos de muestreo, con los ajustes predeterminados. El equipo tenía ocho procesadores lógicos. Un 100 % de CPU en esta tabla equivale a un núcleo lógico completo. La memoria es la media del conjunto de trabajo del proceso. La columna GPU recoge el motor más ocupado en la última lectura.

| Estado | CPU (%) | Memoria (MiB) | Motor GPU (%) |
| --- | ---: | ---: | ---: |
| PNG estático | 0,00 | 233,55 | s/d |
| Vídeo en reproducción | 10,26 | 363,04 | 21,00 |
| Mismo vídeo en pausa manual | 0,92 | 363,03 | 0,00 |
| Vídeo asignado a un monitor ausente | 0,00 | 156,95 | 0,00 |
| Solo decodificación, en reproducción | 6,09 | 167,14 | 11,00 |
| Solo decodificación, en pausa | 0,00 | 164,36 | 0,00 |

La medición de pausa manual conservó el mismo proceso y la misma ventana de fondo. GStreamer confirmó la secuencia de reproducción, pausa y reanudación. La sonda de decodificación contó 113 cuadros durante la muestra activa y 0 durante la pausa. Los valores «s/d» indican que el contador de Windows no proporcionó una lectura para ese proceso.

### Cobertura del escritorio

Al activar ambos diseños, Windows creó dos ventanas hijas de Explorer con las coordenadas y dimensiones de sus monitores. Al salir, el proceso liberó ambas ventanas. Las demás ventanas cubrían los puntos de muestra de las dos pantallas, por lo que quedó pendiente la confirmación visual del color del fondo y de la continuidad entre pantallas.

Con un perfil temporal vacío, el acceso directo local abrió la biblioteca. Tras añadir una asignación al perfil temporal, el siguiente arranque restauró un MP4 y el fondo permaneció visible para Win32 después de cerrar la biblioteca. El lanzamiento se hizo desde el archivo `.lnk`, con el entorno de desarrollo desactivado. En otra prueba, el evento del icono de bandeja abrió la biblioteca y el comando nativo **Salir** cerró el proceso. También se probaron un JSON dañado y una asignación a un archivo ausente. En ambos casos abrió la biblioteca de recuperación y conservó el JSON al cerrar sin aplicar cambios.

Quedan pendientes la comprobación visual en Windows 11, la interacción física con los iconos, la recuperación tras reiniciar el proceso Explorer, la pausa con una batería física al cruzar el umbral y el arranque tras un inicio de sesión real. La prueba de autoarranque creó, reemplazó y retiró un acceso directo dentro de una carpeta temporal. La etiqueta candidata permite identificar esta compilación mientras se completan esas comprobaciones.
