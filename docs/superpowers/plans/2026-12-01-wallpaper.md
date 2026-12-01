# Plan de implementación

El diseño aprobado utiliza Rust 2024, winit, wgpu, egui y GStreamer. El binario orquesta los crates. El acceso a Win32 queda dentro del módulo de plataforma. Comprobar formato, Clippy y pruebas al cerrar cada fase. Documentar por separado la comprobación física de escritorio.

| Fase | Resultado verificable | Casos de prueba |
| --- | --- | --- |
| 1 | Abrir PNG/JPEG con una ventana hija del escritorio y encuadre centrado | Imagen apaisada y vertical, monitor con origen distinto de cero, recuperación de Explorer y salida limpia |
| 2 | Vídeos locales con reloj y bucle, GIF con sus retardos | Fin de flujo, archivo inválido, códec ausente y orden de fotogramas |
| 3 | Asignación por monitor y escena extendida | Coordenadas negativas, escalas distintas y desconexión de monitor |
| 4 | Bandeja, biblioteca con previsualización, restauración y autoarranque | Eliminar sin borrar el original, config inválida y cierre desde la bandeja |
| 5 | Pausa, FPS y calidad | Causas de pausa simultáneas, batería desconocida y ausencia de redibujados continuos en imágenes |

Usar commits Conventional Commits y fusionar cada rama feature en main. Reservar v0.1.0 para el MVP verificado.
