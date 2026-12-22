// Sin consola: el popup y `abrir` no muestran ventanas negras. El hook igual recibe stdin de Claude Code.
#![windows_subsystem = "windows"]

mod ajustes;
mod animacion;
mod arranque;
mod aviso;
mod atajo;
mod botones;
mod celular;
mod cola;
mod color;
mod foco;
mod opencode;
mod plugin_opencode;
mod origen;
mod permiso;
mod hook;
mod no_molestar;
mod pendientes;
mod pila;
mod registro;
mod resumen;
mod preferencias;
mod servidor;
mod turno;
mod uri;
mod win;

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;

/// El aviso como viaja por el pipe; queda una copia en %TEMP% para diagnosticar qué origen se detectó.
fn serializar_y_guardar(aviso: &aviso::Aviso) -> Option<Vec<u8>> {
    let datos = serde_json::to_vec(aviso).ok()?;
    let _ = std::fs::write(win::dir_temp().join("ultimo-aviso.json"), &datos);
    Some(datos)
}

struct PuertosReales {
    registro_dias: u64,
}

impl hook::Puertos for PuertosReales {
    fn guardar_diagnostico(&self, crudo: &str) {
        let dir = win::dir_temp();
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("ultima-entrada.json"), crudo);
    }
    fn enviar(&self, aviso: &aviso::Aviso) -> bool {
        let Some(datos) = serializar_y_guardar(aviso) else { return false };
        win::pipe::enviar(&datos)
    }
    fn pedir(&self, aviso: &aviso::Aviso, _pedido: &permiso::Pedido, restante_ms: u64) -> Option<permiso::Decision> {
        let datos = serializar_y_guardar(aviso)?;
        win::pipe::pedir(&datos, restante_ms)
    }
    fn ahora_ms(&self) -> u64 {
        ahora_monotono_ms()
    }
    fn registrar(&self, evento: &registro::Evento) {
        let Some(ruta) = win::ruta_registro() else { return };
        if let Err(e) = registro::anexar(&ruta, evento, evento.ts, self.registro_dias) {
            win::registrar_error("registro", e);
        }
    }
    fn esperar_pedido(&self, pedido: &permiso::Pedido, plazo: &permiso::Plazo) -> permiso::Decision {
        let Ok(datos) = serde_json::to_vec(&permiso::Espera { esperar: pedido.id }) else { return permiso::Decision::SinDecision };
        // El popup recién lanzado tarda un momento en abrir el pipe: se reintenta (~4 s), descontando del plazo del hook.
        let intento = || {
            let restante = plazo.restante_ms(ahora_monotono_ms());
            if restante == 0 {
                return Some(permiso::Decision::SinDecision);
            }
            win::pipe::pedir(&datos, restante)
        };
        arranque::con_reintentos(40, 100, &intento, &|ms| std::thread::sleep(std::time::Duration::from_millis(ms))).unwrap_or(permiso::Decision::SinDecision)
    }
    fn lanzar_popup(&self, aviso: &aviso::Aviso) -> bool {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(exe) = std::env::current_exe() else { return false };
        let Ok(json) = serde_json::to_string(aviso) else { return false };
        // Que el popup no herede los pipes de stdio de Claude Code: si los heredara, Claude esperaría a que se cierren.
        win::no_heredar_stdio();
        std::process::Command::new(exe)
            .arg("popup")
            .arg(json)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
    }
}

/// Ahora, en milisegundos desde 1970 (UTC); 0 si el reloj está antes de 1970.
fn ahora_epoch_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

/// Milisegundos desde que arrancó el hook (reloj monótono): mide el tope total de espera.
fn ahora_monotono_ms() -> u64 {
    static INICIO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    u64::try_from(INICIO.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Id del pedido de este hook: único entre hooks concurrentes (reloj + proceso).
fn nuevo_id_pedido() -> u64 {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    nanos ^ (u64::from(std::process::id()) << 40)
}

/// El título que Claude Code le puso a la ventana: el último `ai-title` del transcript.
/// Se empieza por la cola (256 KiB): `ai-title` se reescribe en cada turno y casi siempre está ahí. Un turno con
/// resultados grandes lo empuja más atrás, y entonces se sigue leyendo hacia atrás (revisión de #13).
fn titulo_de_la_ventana_claude(crudo: &str) -> Option<String> {
    const COLA_TRANSCRIPT: u64 = 256 * 1024;
    // Hasta acá se busca hacia atrás: más es un transcript enorme sin título, y el hook no puede tardar por eso.
    const TOPE_TRANSCRIPT: u64 = 16 * 1024 * 1024;
    let entrada: serde_json::Value = serde_json::from_str(crudo).ok()?;
    let ruta = entrada.get("transcript_path")?.as_str()?;
    let largo = std::fs::metadata(ruta).ok()?.len();
    turno::titulo_leyendo_hacia_atras(&|max| Some((win::leer_cola(ruta, max)?, max >= largo)), COLA_TRANSCRIPT, TOPE_TRANSCRIPT)
}

fn correr_hook() {
    ahora_monotono_ms(); // fija el origen del reloj: el tope de espera cuenta desde acá
    let mut crudo = String::new();
    let _ = std::io::stdin().read_to_string(&mut crudo);
    let leer = |ruta: &str| std::fs::read_to_string(ruta).ok();
    // Solo un payload de opencode paga el parseo extra; el de Claude Code se descarta con un `contains` de la clave `agente`.
    let foco = opencode::foco_de(&crudo);
    // opencode no tiene modo VS Code: el entorno de un Claude Code que lo haya lanzado no cuenta.
    let entrypoint = if foco.is_some() { None } else { std::env::var("CLAUDE_CODE_ENTRYPOINT").ok() };
    // El título de la ventana solo se calcula si la consola y los padres no alcanzaron (ver `localizar`).
    let titulo = || match &foco {
        Some(f) => f.titulo.as_deref().map(opencode::titulo_en_ventana),
        None => titulo_de_la_ventana_claude(&crudo),
    };
    let hilo_de_delta = std::env::var("DELTA_CURRENT_THREAD_ID").ok();
    let origen = origen::de_delta(entrypoint.as_deref(), hilo_de_delta.as_deref())
        .unwrap_or_else(|| win::ventana::localizar(entrypoint.as_deref(), foco.as_ref().and_then(|f| f.pid), &titulo));
    let prefs = preferencias::cargar(&|| std::fs::read_to_string(win::ruta_preferencias()?).ok());
    let ahora_ms = ahora_epoch_ms();
    let ctx = aviso::Contexto {
        entrypoint: entrypoint.as_deref(),
        hora: win::hora_local(),
        leer_archivo: &leer,
        origen,
        ahora_ms,
        min_turno_segundos: prefs.min_turno_segundos,
        permiso_espera_segundos: prefs.permiso_espera_segundos,
        id_pedido: nuevo_id_pedido(),
    };
    // Un permiso decidido desde la tarjeta se contesta por stdout; sin decisión no se imprime nada.
    let salida = match hook::procesar(&crudo, &ctx, &PuertosReales { registro_dias: prefs.registro_dias }) {
        hook::Resultado::Decidido(d) => d.salida_hook(),
        hook::Resultado::DecididoOpencode(d) => d.salida_opencode(),
        _ => None,
    };
    if let Some(salida) = salida {
        let mut out = std::io::stdout();
        let _ = out.write_all(salida.as_bytes());
        let _ = out.flush();
    }
}

/// `claude-notif resumen [--dias N]`: imprime en la consola desde la que se lo llamó. Devuelve el código de salida.
fn correr_resumen(args: &[String]) -> i32 {
    win::adjuntar_consola();
    let Ok(dias) = resumen::dias_de_args(args) else {
        eprintln!("{}", resumen::USO);
        return 1;
    };
    let contenido = win::ruta_registro().and_then(|r| std::fs::read(r).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let desde = resumen::inicio_de_ventana(ahora_epoch_ms(), win::offset_local_minutos(), dias);
    print!("{}", resumen::mostrar(&resumen::resumir(&registro::leer(&contenido), desde), dias));
    0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("popup") => win::popup::correr(args.get(2).and_then(|j| serde_json::from_str(j).ok())),
        Some("abrir") => {
            if let Some(d) = args.get(2).and_then(|u| uri::leer(u)) {
                win::abrir::abrir(&d);
            }
        }
        Some("instalar") => std::process::exit(win::instalar::instalar()),
        Some("resumen") => std::process::exit(correr_resumen(&args[2..])),
        // Por defecto (y con "hook"): lo llama Claude Code. Siempre sale con 0 para no frenarlo.
        _ => correr_hook(),
    }
}
