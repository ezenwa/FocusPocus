# Migración a Rust — FocusPocus 2.2.0

## Alcance

El motor residente, el instalador y el desinstalador están escritos en Rust. La interfaz de configuración conserva C# y WinUI 3. Los usuarios reciben **un único `FocusPocus-Setup-2.2.0.exe`**, que incluye la aplicación y sus runtimes; no usa Inno Setup ni descarga dependencias durante la instalación.

El motor WPF retirado se eliminó después de comprobar sus referencias y trasladar los iconos usados a `assets/icons`. Los dos crates Rust comparten el manifiesto de Windows en `assets/windows/app.manifest`.

## Componentes activos

| Carpeta | Función |
| --- | --- |
| `crates/engine` | Motor Win32, Direct2D, DirectComposition, DirectWrite, hooks, atajos y bandeja |
| `src/FocusPocus.UI` | Interfaz WinUI y configuración |
| `crates/setup` | Instalador con ZIP integrado y desinstalador independiente en `src/bin/uninstall.rs` |
| `tests/FocusPocus.Settings.Tests` | Pruebas de la configuración C# sin dependencias de WinUI |

Los hooks tienen un hilo y un bucle de mensajes propios. Sus callbacks publican eventos y regresan; no dibujan, consultan accesibilidad ni escriben archivos. El seguimiento del cursor agrupa los eventos y limita el dibujo mediante un temporizador de 16 ms que se detiene al terminar el movimiento o las animaciones. Los recursos gráficos se crean al mostrar el primer efecto. Si no hay GPU disponible se intenta usar WARP.

Las notificaciones de archivos sustituyen las consultas periódicas de configuración. Un evento de primer plano sustituye la búsqueda periódica del proceso de configuración. Los campos del JSON mantienen sus nombres y valores predeterminados; se aceptan los nombres de teclas de WPF y WinUI. Ambos procesos usan `Local\FocusPocus.Settings.v2`, guardan por reemplazo atómico y combinan solo los campos modificados para conservar cambios concurrentes y propiedades desconocidas. Un JSON inválido se conserva.

La detección de contraseñas combina `ES_PASSWORD` con UI Automation. Cuando no es posible inspeccionar el control, se omite el indicador de teclas. Los eventos y las etiquetas de teclas no se escriben en los registros.

## Compilación y distribución

Se necesita Windows x64, Rust estable con MSVC, las herramientas C++ de Visual Studio, Windows SDK y .NET 8 SDK. Rust se configura mediante `rust-toolchain.toml`; las dependencias se fijan en `Cargo.lock`.

```powershell
.\scripts\build.ps1
```

El script ejecuta las pruebas Rust y C#, compila el motor y el desinstalador, publica WinUI con .NET y Windows App SDK incluidos, y comprime el contenido. Después incorpora ese archivo al ejecutable Rust del instalador. El motor y el instalador enlazan estáticamente el runtime de C/C++.

- Entrega: `dist/FocusPocus-Setup-2.2.0.exe` y su archivo `.sha256`.
- Carpeta ejecutable: `publish/FocusPocus-2.2.0-win-x64`.
- ZIP interno de compilación: `publish/FocusPocus-payload-2.2.0.zip`; no se necesita para ejecutar el instalador.

La instalación normal usa `%LOCALAPPDATA%\Programs\FocusPocus`, crea un acceso directo del menú Inicio y registra la desinstalación en HKCU. No requiere elevación. La extracción se prepara en una carpeta contigua antes de reemplazar la instalación, y los archivos ajenos a la aplicación se conservan. El desinstalador elimina los archivos registrados por el instalador y conserva `%APPDATA%\FocusPocus`.

## Verificación

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
dotnet run --project tests/FocusPocus.Settings.Tests -c Release
.\scripts\verify-package.ps1 -RenderTest
```

La última prueba instala en una carpeta temporal con espacios y caracteres no ASCII, verifica los runtimes y el motor incluido, reinstala, ejecuta los efectos y desinstala. Se deshabilitan el registro de instalación, el inicio automático y el lanzamiento de la interfaz durante esa prueba. Se comprueba la conservación de un archivo ajeno a la aplicación. Las pruebas de registro y acceso directo usan claves y rutas temporales independientes de la instalación real.

Resultados locales: siete pruebas Rust aprobadas; pruebas C# de combinación concurrente, propiedades desconocidas, notificaciones y preservación de JSON inválido aprobadas; compilación y análisis Clippy sin advertencias. El diagnóstico gráfico confirmó aceleración de GPU, hooks instalados, cero errores de renderizado, ventana que deja pasar el hit test y ausencia de fotogramas nuevos en reposo.

Una muestra del motor Release con todos los efectos desactivados y la interfaz cerrada registró 12,3 MiB residentes, 2,2 MiB privados y 0 ms adicionales de CPU en ocho segundos según los contadores de Windows. Es una muestra de reposo local, no una comparación controlada ni una garantía de consumo durante los efectos.

## Validación pendiente

La revisión visual de la interfaz y los efectos sigue pendiente, junto con una prueba física de varios monitores y escalas DPI diferentes. El diagnóstico gráfico automatizado ejercita el monitor activo.
