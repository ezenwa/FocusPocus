<p align="center">
  <img src="images/focuspocus-banner.png" alt="FocusPocus — Magia que sigue tus movimientos" width="100%">
</p>

# FocusPocus

FocusPocus es una utilidad moderna para Windows 11 que destaca el puntero, visualiza los clics y muestra teclas o atajos durante presentaciones, grabaciones y demostraciones.

[Descargar la versión más reciente](https://github.com/ezenwa/FocusPocus/releases/latest) · [README en inglés](../README.md)

## Así funciona

<p align="center">
  <img src="images/focuspocus-demo.gif" alt="Demostración del foco, los efectos de clic, los atajos y la configuración de FocusPocus" width="800">
</p>

## Funciones

- Foco ajustable hasta 800 px con difuminado de contorno.
- Transiciones suaves entre monitores.
- Color y opacidad configurables para el overlay.
- Visualización de clics y sonido opcional.
- Visualización de teclas con modo «solo atajos» y protección de campos de contraseña.
- Atajos globales para foco, clics, teclas, tamaño y opacidad.
- Interfaz nativa WinUI 3 con Mica y controles de Windows 11.
- Inicio con Windows directamente en la bandeja.
- Búsqueda de actualizaciones mediante GitHub Releases.
- Interfaz en español e inglés.

## Instalación

1. Abre la [última publicación](https://github.com/ezenwa/FocusPocus/releases/latest).
2. Descarga `FocusPocus-Setup-<versión>.exe`.
3. Ejecuta el instalador.

El instalador es un único ejecutable escrito en Rust. Incluye los runtimes de .NET y Windows App SDK, instala en `%LOCALAPPDATA%\Programs\FocusPocus` y no requiere Inno Setup ni permisos de administrador. Puedes desinstalar desde Configuración de Windows o con `Uninstall.exe`; tu configuración se conserva.

## Privacidad

Los eventos del puntero y teclado se procesan localmente. FocusPocus no transmite las entradas capturadas y oculta las teclas cuando un campo de contraseña estándar de Windows tiene el foco. La búsqueda de actualizaciones solo consulta metadatos públicos de GitHub cuando el usuario pulsa el botón correspondiente.

## Arquitectura

FocusPocus separa la interfaz de configuración del motor que permanece activo en segundo plano:

- `FocusPocus.exe`: interfaz nativa de configuración desarrollada con WinUI 3.
- `FocusPocus.Engine.exe`: motor Rust con overlay Direct2D/DirectComposition, hooks de entrada en un hilo dedicado, atajos y bandeja.

El instalador y el desinstalador también están escritos en Rust. Los procesos se sincronizan mediante notificaciones de archivos y un mutex compartido; al guardar se combinan los campos modificados. El motor deja de programar fotogramas cuando no hay movimiento ni animaciones. Los iconos compartidos y el manifiesto de los binarios Rust están en `assets/`; se eliminó el motor WPF retirado.

```mermaid
flowchart LR
    User([Usuario])
    Input[Entrada de puntero<br/>y teclado de Windows]
    Startup[Inicio de Windows]
    Releases[(API de GitHub Releases)]

    subgraph FocusPocus
        UI[FocusPocus.exe<br/>Configuración WinUI 3]
        Settings[(%APPDATA%\FocusPocus<br/>settings.json)]

        subgraph Engine[FocusPocus.Engine.exe]
            Controller[Controlador y<br/>sincronización de ajustes]
            Tray[Bandeja del sistema<br/>y atajos globales]
            Hooks[Hooks de entrada<br/>de bajo nivel]
            Overlay[Overlay Rust y Direct2D<br/>de foco y efectos de entrada]
        end
    end

    User --> UI
    UI <--> Settings
    UI -. Buscar actualizaciones .-> Releases
    Settings --> Controller
    Startup --> Controller
    User --> Tray
    Input --> Hooks
    Tray --> Controller
    Hooks --> Controller
    Controller --> Overlay
```

## Compilación

Requiere Rust estable para `x86_64-pc-windows-msvc`, las herramientas de compilación C++ de Visual Studio, Windows SDK y .NET 8 SDK para la interfaz. Los usuarios finales no necesitan instalar estas herramientas.

```powershell
dotnet build .\src\FocusPocus.UI\FocusPocus.UI.csproj -c Release
cargo build --release -p focuspocus-engine
.\scripts\build.ps1
```

`scripts/build.ps1` ejecuta las pruebas Rust y C#, compila ambos componentes e incluye las dependencias en `dist/FocusPocus-Setup-<versión>.exe`, junto con su SHA-256. No usa un compilador de instaladores externo.

Para verificar instalación, actualización y desinstalación en una carpeta temporal:

```powershell
.\scripts\verify-package.ps1
```

La opción `-RenderTest` también muestra brevemente los efectos en un escritorio interactivo. Consulta las [notas de migración](RUST-MIGRATION.md).

Las comprobaciones satisfactorias eliminan sus archivos temporales. Usa `-KeepArtifacts` para conservarlos al depurar; los fallos conservan su carpeta de diagnóstico.

## Organización del proyecto

- `crates/engine` y `crates/setup`: código Rust, con pruebas unitarias junto a los módulos. Las futuras pruebas de integración Rust van en `tests/` dentro de su crate.
- `src/FocusPocus.UI`: tipos C# y vistas XAML de WinUI; `tests/FocusPocus.Settings.Tests`: comprobaciones de integración C#.
- `assets/icons` y `assets/windows`: recursos compartidos de la aplicación.
- `docs` y `docs/images`: guías y medios de documentación.
- `scripts`: automatización; `dist`: instalador generado y checksum.

Los manifiestos del workspace, `Cargo.lock`, la configuración de herramientas y la solución de Visual Studio permanecen en la raíz. `target`, `bin`, `obj` y `publish` son productos regenerables ignorados por Git. Las capturas temporales, los registros, los respaldos y las exportaciones del repositorio deben quedar fuera del código fuente.

## Licencia

[MIT](../LICENSE)
