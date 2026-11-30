# claude-notif

Notificaciones nativas de Windows para [Claude Code](https://claude.com/claude-code): te avisa qué chat terminó o te
está esperando, y con un clic te lleva a él, sea un chat de la extensión de VS Code o de una terminal.

- **Terminó**: tarjeta oscura que se va sola a los 8 segundos.
- **Te toca** (pide permiso o te hizo una pregunta): tarjeta teñida con el color de énfasis de Windows, que queda
  hasta que la cierres o vayas al chat, con un sonido suave.
- **Permitir o rechazar desde la tarjeta**: cuando Claude pide permiso para una herramienta, la tarjeta muestra qué
  quiere hacer (el comando de Bash, o la ruta del archivo que va a editar) con dos botones, **Permitir** y
  **Rechazar**. Con un clic le contestás a Claude sin cambiar de ventana. El clic en el resto de la tarjeta sigue
  llevándote al chat, y ahí aparece el diálogo de siempre. Las preguntas (`AskUserQuestion`) y los planes
  (`ExitPlanMode`) no llevan botones: hay que contestarlos en el chat.
- Muestra el proyecto (con sus iniciales en un color fijo), el estado, la hora y un resumen de hasta 6 líneas. Si el
  chat corre en un worktree de Claude (`.claude/worktrees/<nombre>`), muestra el repo y el nombre del worktree.
- **Clic**: trae al frente la ventana de VS Code del proyecto (y abre esa sesión de la extensión), o la ventana de
  terminal donde corre el chat. La ✕ cierra la tarjeta.
- No avisa si ya estás mirando ese chat; en una terminal con varias pestañas, solo cuenta la pestaña del chat.
- También deja una copia en el Centro de notificaciones de Windows (sin banner), si las notificaciones están activadas.

## Rendimiento

Un solo `claude-notif.exe` (~500 KB) en Rust. Medido en Windows 11:

| | |
|---|---|
| Hook (lo que espera Claude Code) | ~80 ms; ~220 ms el primer aviso |
| Popup con tarjetas | ~18 MB de memoria, 0 % de CPU en reposo |
| Animaciones | las hace el compositor de Windows (DirectComposition), no el proceso |
| Sin avisos | el proceso se cierra al minuto: en reposo no existe |

## Requisitos

- Windows 10 1903+ u 11.
- Para compilar: [Rust](https://rustup.rs) con el toolchain `x86_64-pc-windows-gnu` (no necesita Visual Studio).

## Instalar

```bat
git clone https://github.com/JuanAlderete/claude-notif.git
cd claude-notif\rust
compilar.cmd build --release
copy target\release\claude-notif.exe ..\
..\claude-notif.exe instalar
```

`instalar` hace tres cosas, todas en tu usuario (sin permisos de administrador):

1. Agrega los hooks `Stop`, `Notification` y `PermissionRequest` a `~/.claude/settings.json`, sin tocar los que ya
   tenés, y deja una copia en `settings.json.antes-notificaciones.bak`. El de `PermissionRequest` lleva `timeout` 360
   porque espera tu respuesta. Si ya tenías una instalación anterior, volvé a correr `instalar`: suma solo el hook nuevo.
2. Registra el remitente "Claude Code" para el Centro de notificaciones.
3. Registra el protocolo `claude-notif://`, que usa el clic desde el Centro de notificaciones.

Las sesiones de Claude Code que ya estaban abiertas toman los hooks al reiniciarse.

## Desinstalar

1. Sacá de `~/.claude/settings.json` las entradas de `Stop`, `Notification` y `PermissionRequest` que llaman a
   `claude-notif.exe hook` (o restaurá el `.bak`).
2. Borrá las claves `HKCU\Software\Classes\claude-notif` y `HKCU\Software\Classes\AppUserModelId\Claude.Notificaciones`.
3. Borrá la carpeta.

## Cómo funciona

```
Claude Code ──hook (stdin JSON)──> claude-notif.exe hook ──named pipe──> claude-notif.exe popup
                                    │ arma el aviso y averigua           │ ventana sin foco, tarjetas
                                    │ dónde corre el chat                │ Direct2D + DirectComposition
                                    └ si no hay popup, lo lanza          └ se cierra solo al minuto
```

- `src/` tiene la lógica pura (con tests): armar el aviso, worktrees, colores y contraste, posiciones de la pila,
  curvas de animación, la URI del protocolo y la elección de ventana.
- `src/win/` tiene solo las llamadas a Windows: pipe, popup, dibujo, toast, ventanas, abrir e instalar.
- El hook nunca rompe a Claude Code: siempre sale con 0. Solo espera en un `PermissionRequest` con botones, hasta
  `permiso_espera_segundos` (300 por defecto, tope 340; se cambia en `%APPDATA%\claude-notif\ajustes.json`). Si
  llega la decisión de la tarjeta, la imprime (`allow`, o `deny` con el mensaje "Rechazado desde la notificación").
  En cualquier otro caso no imprime nada y Claude Code muestra su diálogo normal: tiempo vencido, error, tarjeta
  cerrada con la ✕ o reemplazada por otra del mismo chat, clic en el cuerpo, chat al frente, pantalla completa o
  bloqueada, popup cerrado. Si ya estás mirando ese chat, ni siquiera espera.
- El pipe lleva el aviso con un id de pedido. El popup confirma y deja la conexión abierta; cuando la tarjeta se
  resuelve, escribe un byte (permitir, rechazar o sin decisión) y el hook lo lee. Cada pedido se resuelve una sola vez.
- El aviso `permission_prompt` de `Notification` se ignora: el `PermissionRequest` ya lo cubre y llega antes.
- El protocolo `claude-notif://` se puede invocar desde un navegador, así que solo acepta carpetas locales
  (`C:\...`), nunca rutas de red.

```bat
cd rust
compilar.cmd test
```

Diagnóstico: `%TEMP%\claude-notif\` guarda la última entrada del hook, el último aviso armado y `errores.log`.
