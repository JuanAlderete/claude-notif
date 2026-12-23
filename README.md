# claude-notif

Notificaciones nativas de Windows para [Claude Code](https://claude.com/claude-code): te avisa qué chat terminó o te
está esperando, y con un clic te lleva a él, sea un chat de la extensión de VS Code o de una terminal.

- **Terminó**: tarjeta oscura que se va sola a los 8 segundos.
  Si el turno cierra con un subagente, workflow o teammate todavía trabajando (el `background_tasks` del hook `Stop`),
  no avisa ni queda en el registro: el agente va a seguir solo. Si termina en una pregunta, avisa igual. Los comandos de
  shell y los monitores en segundo plano no silencian nada.
  La duración y los archivos cuentan desde tu último pedido, aunque en el medio un agente o un aviso de tarea haya
  despertado a Claude.
- **Te toca** (pide permiso o te hizo una pregunta): tarjeta teñida con el color de énfasis de Windows, que queda
  hasta que la cierres o vayas al chat, con un sonido suave.
- **Permitir o rechazar desde la tarjeta**: cuando Claude pide permiso para una herramienta, la tarjeta muestra qué
  quiere hacer (el comando de Bash, o la ruta del archivo que va a editar) con dos botones, **Permitir** y
  **Rechazar**. Con un clic le contestás a Claude sin cambiar de ventana. El clic en el resto de la tarjeta sigue
  llevándote al chat, y ahí aparece el diálogo de siempre. Las preguntas (`AskUserQuestion`) y los planes
  (`ExitPlanMode`) no llevan botones: hay que contestarlos en el chat (la tarjeta muestra la pregunta o la primera
  línea del plan). Si la acción no se ve completa en la tarjeta (un comando largo o con varias líneas, o un subagente
  o un `WebFetch`, que se resumen con su descripción o su URL y dejan afuera el prompt), solo queda
  **Rechazar** y un aviso para responder en el chat: nunca se aprueba algo que no se puede leer entero. Los botones
  ignoran los clics durante los primeros 600 ms, para que un clic apurado no apruebe nada por accidente.
- Muestra el proyecto (con sus iniciales en un color fijo), el estado, la hora y un resumen de hasta 6 líneas. Si el
  chat corre en un worktree de Claude (`.claude/worktrees/<nombre>`), muestra el repo y el nombre del worktree.
- **Clic**: trae al frente la ventana de VS Code del proyecto (y abre esa sesión de la extensión), o la ventana de
  terminal donde corre el chat. En Git Bash la ventana se identifica por el título que le pone el agente (Claude Code y
  opencode lo hacen), así que aun con varias ventanas abiertas te lleva a la correcta. Si el título no alcanza, el chat
  corre en Git Bash y hay una sola ventana de Git Bash, va a esa; si dos ventanas tienen el mismo título, no adivina y
  el clic sólo cierra la tarjeta. La ✕ cierra la tarjeta, pero el chat sigue en la cola hasta que lo visites o venza.
- **Chats de Delta**: si el chat corre dentro de la app Delta (el hook ve `CLAUDE_CODE_ENTRYPOINT=delta`
  y `DELTA_CURRENT_THREAD_ID`), el clic abre `delta://thread/<id>`: Delta pasa al frente en ese hilo, no solo se abre la app.
  Delta no informa qué hilo tenés a la vista, así que estos chats nunca se silencian por "ya lo estás mirando". El
  atajo global también te lleva al hilo.
- **Atajo global** (`Ctrl+Alt+C` por defecto): lleva al próximo chat que te espera, aunque la tarjeta ya se haya ido.
  El orden es primero los chats que esperan una respuesta (permiso o pregunta), el más viejo antes, y después los
  "Terminó" que todavía no viste. Cada pulsación enfoca uno y lo saca de la cola; también sale cuando vas a ese chat
  por tu cuenta y tocás algo ahí, o cuando contestás su permiso desde la tarjeta. Los "Terminó" vencen a los 30 minutos y las
  esperas a las 2 horas. Una cola con chats mantiene vivo el popup hasta entonces (si no, se cierra al minuto). Se cambia en `%APPDATA%\claude-notif\ajustes.json`:
  `"atajo": "Ctrl+Shift+N"` (modificadores `Ctrl`, `Alt`, `Shift` y `Win`; tecla de la A a la Z, del 0 al 9 o de la
  F1 a la F24; hace falta al menos un modificador) y `"cola_termino_minutos": 30`. Si el atajo no se entiende se
  usa el de fábrica, y si otra aplicación ya lo tiene el motivo queda en `%TEMP%\claude-notif\errores.log`; en los
  dos casos lo demás sigue andando.
- **Aviso al celular** (opcional, con [ntfy](https://ntfy.sh)): si un permiso o una pregunta lleva 5 minutos sin
  atenderse y vos estás ausente (5 minutos sin tocar teclado ni mouse, o la pantalla bloqueada), el popup manda un
  aviso a tu teléfono: "<proyecto> · Te toca" y "Necesita permiso para Bash" o "Te hizo una pregunta". Es uno solo por
  espera, aunque lleguen avisos repetidos del mismo chat (un permiso y su notificación, o un recordatorio). Si
  contestás, o tocás algo estando en ese chat, o volvés a la PC antes, no se manda nada; un chat que quedó al frente
  mientras te ibas (un minuto o más sin tocar nada) sigue esperando, así que también avisa; si estás tocando algo, ya
  lo estás viendo. Una espera nueva, después de contestar o de tocar algo desde la anterior, cuenta aparte. Sin
  el aviso configurado, estas esperas no mantienen abierto el popup. Avisa aunque la ventana del chat no se pueda enfocar con el atajo. "Terminó" nunca se manda. Para activarlo, instalá la app de ntfy en el celular, suscribite a
  un tópico y poné su nombre en `%USERPROFILE%\.claude\ntfy-topico.txt` (una línea) o en `ajustes.json`:
  `"ntfy_topico": "mi-tópico-largo"` (de 1 a 64 caracteres: letras, números, `-` y `_`). Sin tópico queda apagado, en
  silencio; si el tópico o el servidor no sirven, el motivo queda en `errores.log` (sin repetir el tópico). También se
  ajustan `"sin_atender_minutos": 5`, `"ausente_minutos": 5` y `"ntfy_servidor": "https://ntfy.sh"` (para un servidor
  propio). Un error del servidor (por ejemplo el 429 por exceso de avisos) deja una línea en el log y no se reintenta.
  **Privacidad**: los tópicos de ntfy.sh son públicos para quien conozca el nombre, así que elegí uno largo y difícil
  de adivinar. Lo único que sale de tu PC es el nombre del proyecto, el estado y el nombre de la herramienta; nunca
  el resumen del chat, el comando ni los archivos.
- No avisa si ya estás mirando ese chat; en una terminal con varias pestañas, solo cuenta la pestaña del chat.
- También deja una copia en el Centro de notificaciones de Windows (sin banner), si las notificaciones están activadas.

## Registro y resumen

Cada evento del hook que avisa (o que avisaría: también los turnos cortos que se silencian) deja una línea en
`%LOCALAPPDATA%\claude-notif\registro.jsonl`:

```json
{"ts":1796050000000,"sesion":"a-1","proyecto":"ordenes","evento":"termino","duracion_s":252,"resultado":"ok","inicio":1796049748000}
```

- `ts`: cuándo pasó (milisegundos desde 1970, UTC). `evento`: `termino`, `permiso` o `pregunta`. `duracion_s` y
  `resultado` (`ok`, `fallo`, `pregunta`) aparecen solo cuando se pudieron leer del transcript. `inicio` es cuándo
  arrancó lo que terminó (tu último pedido); de ahí sale cuánto tardaste en volver. `suprimido: true` marca un turno
  corto que no avisó.
- **Privacidad**: la línea nunca lleva el resumen del chat, comandos, rutas de archivos ni las entradas de las
  herramientas; solo el nombre del proyecto, el id de la sesión, el tipo de evento y los tiempos. Nada sale de tu PC.
- Escribir el registro nunca frena al hook: si falla, el motivo queda en `%TEMP%\claude-notif\errores.log` y el hook
  sigue y sale con 0.
- **Retención**: `"registro_dias": 90` en `ajustes.json`. Cuando la línea más vieja se pasa del límite por más de un día,
  el archivo se reescribe sin lo viejo (a lo sumo una vez por día); las líneas rotas se descartan en esa reescritura.
  Con `0` no se registra nada.

`claude-notif.exe resumen [--dias N]` cuenta, por proyecto, los turnos, cuánto esperó Claude por vos y la mediana de
tu tiempo de respuesta. Sin `--dias` es hoy (día calendario local); `--dias 7` son los últimos 7 días, contando hoy.
La respuesta es el tiempo desde un "Terminó" o una pregunta hasta tu próximo pedido en esa sesión; las esperas de más de
24 horas se ignoran (te fuiste), igual que un "Terminó" al que todavía no volviste. Si antes de que vuelvas llegan más
tarjetas del mismo chat, es una sola espera, contada desde la primera (una
pregunta emergente a mitad de turno no se suma a las anteriores). Un permiso no cuenta como espera.

```
Hoy
Proyecto  Turnos  Esperó por vos  Mediana
ordenes       12  1h 15m          10m 00s
api            3  45s             45s
Total         15  1h 15m          7m 30s
```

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

`instalar` hace tres cosas (más una opcional, si usás [opencode](#opencode)), todas en tu usuario (sin permisos de administrador):

1. Agrega los hooks `Stop`, `Notification` y `PermissionRequest` a `~/.claude/settings.json`, sin tocar los que ya
   tenés, y deja una copia en `settings.json.antes-notificaciones.bak`. El de `PermissionRequest` lleva `timeout` 360
   porque espera tu respuesta. Si ya tenías una instalación anterior, volvé a correr `instalar`: suma solo el hook nuevo.
2. Registra el remitente "Claude Code" para el Centro de notificaciones.
3. Registra el protocolo `claude-notif://`, que usa el clic desde el Centro de notificaciones.

Las sesiones de Claude Code que ya estaban abiertas toman los hooks al reiniciarse.

## opencode

También avisa de las sesiones de [opencode](https://opencode.ai): "Terminó" (o falló), permisos con **Permitir** y
**Denegar** en la tarjeta, y preguntas. Las tarjetas y los avisos llevan la etiqueta "· opencode". La cola, el celular,
no molestar y el registro funcionan igual que con Claude Code.

- **Cómo se instala:** el mismo `instalar`. El plugin viene dentro del exe y se escribe en
  `%USERPROFILE%\.config\opencode\plugins\claude-notif.ts` solo si existe `~/.config/opencode/`. No toca `opencode.json`. Volver a
  correr `instalar` lo actualiza (por ejemplo si movés el exe). Es independiente de lo de Claude Code: se intenta aunque este falle, y si algo falla `instalar` lo informa y sale con 1.
- **Requisitos:** opencode 2.x con la API V2 de plugins (verificado en 2.4.3).
- **Desinstalar:** borrá `~/.config/opencode/plugins/claude-notif.ts`.
- **Límites conocidos:**
  - No muestra "archivos tocados": opencode no los publica en sus eventos.
  - Con `opencode run` (sin interfaz) opencode rechaza los permisos solo, así que los botones no llegan a ganar.
  - Si opencode corre su servicio compartido en segundo plano, el clic en la tarjeta puede no llegar a la terminal.
- **Tests del plugin:** `node --experimental-strip-types --test "opencode/*.test.ts"` (desde la raíz del repo).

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
opencode ──plugin claude-notif.ts──> (lanza el mismo `hook` con su propio JSON)
```

- `src/` tiene la lógica pura (con tests): armar el aviso, worktrees, colores y contraste, posiciones de la pila,
  curvas de animación, la URI del protocolo y la elección de ventana.
- `opencode/claude-notif.ts` es el plugin de opencode: traduce sus eventos y llama a `claude-notif.exe hook`; no decide
  nada. Va embebido en el exe y `instalar` lo copia con la ruta del exe puesta.
- `src/win/` tiene solo las llamadas a Windows: pipe, popup, dibujo, toast, ventanas, abrir e instalar.
- El hook nunca rompe a Claude Code: siempre sale con 0. Solo espera en un `PermissionRequest` con botones, hasta
  `permiso_espera_segundos` (300 por defecto, tope 340; se cambia en `%APPDATA%\claude-notif\ajustes.json`). Si
  llega la decisión de la tarjeta, la imprime (`allow`, o `deny` con el mensaje "Rechazado desde la notificación").
  En cualquier otro caso no imprime nada y Claude Code muestra su diálogo normal: tiempo vencido, error, tarjeta
  cerrada con la ✕ o reemplazada por otra del mismo chat, clic en el cuerpo, chat al frente, pantalla completa o
  bloqueada, popup cerrado. Si ya estás mirando ese chat, ni siquiera espera.
- El pipe lleva el aviso con un id de pedido. El popup confirma y deja la conexión abierta; cuando la tarjeta se
  resuelve, escribe un byte (permitir, rechazar o sin decisión) y el hook lo lee. Cada pedido se resuelve una sola vez.
- El aviso `permission_prompt` de `Notification` sigue funcionando para las instalaciones que no volvieron a correr
  `instalar` (sin botones). Si la sesión ya tiene una tarjeta del `PermissionRequest`, se descarta y nunca la
  reemplaza.
- Una tarjeta con botones no sobrevive al hook que la espera: vence con su plazo, a los 10 s si ningún hook se
  engancha, o en cuanto el hook desaparece (el popup lo detecta mirando el pipe cada segundo). Todo lo que espera el
  hook (enganche y decisión) comparte un solo tope de `permiso_espera_segundos`.
- El protocolo `claude-notif://` se puede invocar desde un navegador, así que solo acepta carpetas locales
  (`C:\...`), nunca rutas de red.

```bat
cd rust
compilar.cmd test
```

Diagnóstico: `%TEMP%\claude-notif\` guarda la última entrada del hook, el último aviso armado y `errores.log`.
