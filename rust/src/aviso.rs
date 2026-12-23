//! Entrada de un hook de Claude Code -> aviso para el popup.

use crate::origen::Origen;
use crate::permiso::{self, Pedido};
use crate::turno;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Estado {
    Termino,
    Permiso,
    Pregunta,
}

impl Estado {
    pub fn texto(&self) -> &'static str {
        match self {
            Estado::Termino => "Terminó",
            Estado::Permiso => "Te toca · necesita permiso",
            Estado::Pregunta => "Te hizo una pregunta",
        }
    }
}

/// Cómo terminó el turno de un Stop. Pregunta le gana a Fallo, y Fallo a Ok.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Resultado {
    Ok,
    Pregunta,
    Fallo,
}

/// Qué agente avisó. Un aviso viejo, sin el campo, es de Claude Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Agente {
    #[default]
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "opencode")]
    Opencode,
}

/// Un id de sesión que se puede poner en una URL o una línea de comandos sin escapar nada.
pub fn sesion_valida(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aviso {
    pub estado: Estado,
    pub proyecto: String,
    pub iniciales: String,
    pub hora: String,
    pub resumen: String,
    pub sesion: String,
    pub cwd: String,
    /// Carpeta que abre VS Code: la raíz del repo si el chat corre en un worktree de Claude.
    pub carpeta: String,
    /// Nombre del worktree de Claude (`.claude/worktrees/<nombre>`), vacío si no hay.
    pub worktree: String,
    pub abrir_chat: bool,
    pub origen: Origen,
    /// Cuánto tardó el turno que terminó (solo en "Terminó", y solo si se pudo calcular).
    #[serde(default)]
    pub duracion_segundos: Option<u64>,
    /// Cómo terminó el turno (solo en un Stop, y solo si se pudo leer el transcript).
    #[serde(default)]
    pub resultado: Option<Resultado>,
    /// Archivos distintos que el turno editó (solo en un Stop, y solo si se pudo leer el transcript).
    #[serde(default)]
    pub archivos: Option<u32>,
    /// El pedido de permiso al que contesta la tarjeta (solo en un PermissionRequest).
    #[serde(default)]
    pub pedido: Option<Pedido>,
    /// true: viene de una Notification `permission_prompt` (instalaciones sin el hook PermissionRequest): sin pedido ni botones.
    #[serde(default)]
    pub desde_notificacion: bool,
    /// Herramienta que pide permiso (solo en un PermissionRequest); sirve para el aviso al celular, nunca su contenido.
    #[serde(default)]
    pub herramienta: String,
    /// Quién avisó; solo opencode lleva etiqueta en la tarjeta.
    #[serde(default)]
    pub agente: Agente,
}

impl Aviso {
    /// El estado como se lee en la tarjeta: "Terminó en 4m 12s" si se sabe cuánto tardó.
    pub fn texto_estado(&self) -> String {
        let base = match (&self.estado, self.duracion_segundos) {
            (Estado::Termino, Some(s)) => format!("{} en {}", self.estado.texto(), turno::formatear(s)),
            _ => self.estado.texto().to_string(),
        };
        let con_archivos = match self.archivos {
            Some(1) => format!("{base} · 1 archivo"),
            Some(n) if n > 1 => format!("{base} · {n} archivos"),
            _ => base,
        };
        match self.agente {
            Agente::Opencode => format!("{con_archivos} · opencode"),
            Agente::ClaudeCode => con_archivos,
        }
    }

    /// Marca del resultado para texto plano (el toast).
    pub fn marca_texto(&self) -> &'static str {
        match self.resultado {
            Some(Resultado::Fallo) => "✗ ",
            Some(Resultado::Ok) => "✓ ",
            _ => "",
        }
    }
}

pub struct Contexto<'a> {
    pub entrypoint: Option<&'a str>,
    pub hora: (u32, u32),
    pub leer_archivo: &'a dyn Fn(&str) -> Option<String>,
    /// Dónde vive el chat; lo averigua el hook mirando su propio proceso.
    pub origen: Origen,
    /// Ahora, en milisegundos desde 1970 (UTC). Inyectado para que los tests no dependan del reloj.
    pub ahora_ms: i64,
    /// Un "Terminó" de un turno más corto que esto no avisa. 0 avisa siempre.
    pub min_turno_segundos: u64,
    /// Cuánto espera el hook una respuesta desde la tarjeta. 0: los permisos no llevan botones.
    pub permiso_espera_segundos: u64,
    /// Identifica el pedido de permiso de este hook. Inyectado para que los tests no dependan del reloj.
    pub id_pedido: u64,
}

pub(crate) const MAX_RESUMEN: usize = 330; // ~6 líneas de la tarjeta

/// El aviso de un evento más lo que el registro necesita saber de él.
pub struct Construido {
    pub aviso: Aviso,
    /// true: un "Terminó" de turno corto; no se avisa, pero igual es un turno.
    pub suprimido: bool,
    /// Cuándo empezó el turno de un Stop (ms desde 1970), si el transcript lo dice.
    pub inicio_ms: Option<i64>,
}

/// El aviso que hay que mostrar; None si el evento no avisa (ignorado o turno corto).
#[cfg(test)]
pub fn construir_aviso(entrada: &Value, ctx: &Contexto) -> Option<Aviso> {
    construir(entrada, ctx).filter(|c| !c.suprimido).map(|c| c.aviso)
}

/// Como `construir_aviso`, pero un turno corto también vuelve (marcado `suprimido`) para poder registrarlo.
pub fn construir(entrada: &Value, ctx: &Contexto) -> Option<Construido> {
    if crate::opencode::es_opencode(entrada) {
        return crate::opencode::construir(entrada, ctx);
    }
    let cwd = entrada.get("cwd")?.as_str()?;
    let texto_de = |k: &str| entrada.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (mut duracion, mut resultado, mut archivos, mut pedido) = (None, None, None, None);
    let (mut desde_notificacion, mut suprimido, mut inicio_ms) = (false, false, None);
    let mut nombre_herramienta = String::new();
    let (estado, texto) = match entrada.get("hook_event_name").and_then(Value::as_str)? {
        "Stop" => {
            let transcript = entrada.get("transcript_path").and_then(Value::as_str).and_then(|r| (ctx.leer_archivo)(r));
            let mut t = texto_de("last_assistant_message");
            if t.is_empty() {
                t = transcript.as_deref().map(ultimo_texto_del_transcript).unwrap_or_default();
            }
            inicio_ms = transcript.as_deref().and_then(turno::inicio_del_turno);
            let resumen = transcript.as_deref().and_then(turno::resumen_del_turno);
            archivos = resumen.as_ref().map(|r| u32::try_from(r.archivos).unwrap_or(u32::MAX));
            if termina_en_pregunta(&t) {
                resultado = resumen.map(|_| Resultado::Pregunta);
                (Estado::Pregunta, t)
            } else if espera_a_un_agente(entrada) {
                return None;
            } else {
                // Duración desconocida (transcript ausente o raro): se avisa igual, sin mostrarla.
                duracion = inicio_ms.and_then(|i| turno::duracion_desde(i, ctx.ahora_ms));
                // Un turno corto se silencia sólo si lo abrió la persona: el que abre un agente no lo está mirando nadie.
                suprimido = duracion.is_some_and(|s| s < ctx.min_turno_segundos) && transcript.as_deref().is_some_and(turno::lo_inicio_la_persona);
                resultado = resumen.map(|r| if r.fallo { Resultado::Fallo } else { Resultado::Ok });
                (Estado::Termino, t)
            }
        }
        "Notification" => match entrada.get("notification_type").and_then(Value::as_str)? {
            // Sin el hook PermissionRequest (instalación vieja) es el único aviso de permiso: sin pedido ni botones.
            // Con él, el popup descarta este si ya hay una tarjeta del PermissionRequest de la sesión.
            "permission_prompt" => {
                desde_notificacion = true;
                (Estado::Permiso, texto_de("message"))
            }
            "elicitation_dialog" => (Estado::Pregunta, texto_de("message")),
            _ => return None,
        },
        "PermissionRequest" => {
            let herramienta = entrada.get("tool_name").and_then(Value::as_str).unwrap_or("");
            nombre_herramienta = herramienta.to_string();
            let entrada_herramienta = entrada.get("tool_input");
            let texto = permiso::resumen_accion(herramienta, entrada_herramienta);
            let completa = permiso::accion_completa(herramienta, entrada_herramienta) && texto.chars().count() <= MAX_RESUMEN;
            pedido = Some(permiso::pedido_para(herramienta, ctx.id_pedido, ctx.permiso_espera_segundos, completa));
            (Estado::Permiso, texto)
        }
        _ => return None,
    };
    let (proyecto, carpeta, worktree) = ubicar_con(cwd, ctx.leer_archivo);
    let sesion = texto_de("session_id");
    let aviso = Aviso {
        estado,
        iniciales: iniciales(&proyecto),
        proyecto,
        hora: format!("{:02}:{:02}", ctx.hora.0, ctx.hora.1),
        // La acción de un permiso es un comando o una ruta: no es markdown, no se limpia.
        resumen: if pedido.is_some() { recortar(&texto) } else { recortar(&limpiar_markdown(&texto)) },
        abrir_chat: ctx.entrypoint == Some("claude-vscode") && sesion_valida(&sesion),
        sesion,
        cwd: cwd.to_string(),
        carpeta,
        worktree,
        origen: ctx.origen.clone(),
        duracion_segundos: duracion,
        resultado,
        archivos,
        pedido,
        desde_notificacion,
        herramienta: nombre_herramienta,
        agente: Agente::ClaudeCode,
    };
    Some(Construido { aviso, suprimido, inicio_ms })
}

/// El turno cerró con un agente todavía trabajando, que lo va a despertar: no es el final. Un shell o un monitor no
/// cuentan: un servidor de desarrollo no termina nunca y callaría todos los "Terminó".
fn espera_a_un_agente(entrada: &Value) -> bool {
    entrada.get("background_tasks").and_then(Value::as_array).is_some_and(|tareas| {
        tareas.iter().any(|t| matches!(t.get("type").and_then(Value::as_str), Some("subagent" | "workflow" | "teammate")))
    })
}

pub(crate) fn termina_en_pregunta(texto: &str) -> bool {
    texto.trim_end_matches(|c: char| c.is_whitespace() || "*_`)\"'»".contains(c)).ends_with('?')
}

fn texto_de_contenido(contenido: &Value) -> String {
    match contenido {
        Value::String(s) => s.clone(),
        Value::Array(bloques) => bloques
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn ultimo_texto_del_transcript(crudo: &str) -> String {
    crudo
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l.get("type").and_then(Value::as_str) == Some("assistant"))
        .map(|l| texto_de_contenido(l.pointer("/message/content").unwrap_or(&Value::Null)))
        .find(|t| !t.trim().is_empty())
        .unwrap_or_default()
}

/// Saca la sintaxis markdown sin tocar el contenido: los `_`, `#`, `>` y `*` dentro del texto quedan
/// (identificadores, "C#", "a > b"). Solo se van marcadores de línea, de énfasis en el borde de una palabra y backticks.
pub(crate) fn limpiar_markdown(texto: &str) -> String {
    // Se muestran a lo sumo MAX_RESUMEN caracteres: no hace falta procesar un mensaje enorme entero.
    let texto: String = texto.chars().take(2000).collect();
    // [texto](url) -> texto
    let mut sin_links = String::with_capacity(texto.len());
    let mut resto = texto.as_str();
    while let Some(i) = resto.find('[') {
        let tras = &resto[i + 1..];
        match tras.find("](").and_then(|j| tras[j + 2..].find(')').map(|k| (j, j + 2 + k))) {
            Some((j, fin)) => {
                sin_links.push_str(&resto[..i]);
                sin_links.push_str(&tras[..j]);
                resto = &tras[fin + 1..];
            }
            None => {
                sin_links.push_str(&resto[..=i]);
                resto = tras;
            }
        }
    }
    sin_links.push_str(resto);
    sin_links
        .lines()
        .map(|l| {
            let l = l.trim_start();
            let sin_titulo = l.trim_start_matches('#');
            let l = if sin_titulo.len() < l.len() && sin_titulo.starts_with(' ') { sin_titulo } else { l };
            ["- ", "+ ", "* ", "> "].iter().find_map(|m| l.trim_start().strip_prefix(m)).unwrap_or(l)
        })
        .flat_map(|l| l.split_whitespace())
        .map(|p| p.replace('`', "").trim_matches('*').to_string())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn recortar(texto: &str) -> String {
    let chars: Vec<char> = texto.chars().collect();
    if chars.len() <= MAX_RESUMEN {
        return texto.to_string();
    }
    let mut corte = &chars[..MAX_RESUMEN - 1];
    if let Some(espacio) = corte.iter().rposition(|c| *c == ' ') {
        if espacio > MAX_RESUMEN - 30 {
            corte = &corte[..espacio];
        }
    }
    format!("{}…", corte.iter().collect::<String>().trim_end())
}

fn ultimo_segmento(ruta: &str) -> &str {
    ruta.split(['\\', '/']).filter(|s| !s.is_empty()).last().unwrap_or(ruta)
}

/// (proyecto, carpeta para VS Code, worktree). Un chat en `<repo>/.claude/worktrees/<nombre>` es del repo.
pub fn ubicar(cwd: &str) -> (String, String, String) {
    const MARCA: &str = "/.claude/worktrees/";
    let normal = cwd.replace('\\', "/");
    if let Some(p) = normal.find(MARCA) {
        // mismas posiciones: '\\' y '/' ocupan un byte
        if let Some(u) = ubicacion_de_worktree(&cwd[..p], &normal[p + MARCA.len()..]) {
            return u;
        }
    }
    (ultimo_segmento(cwd).to_string(), cwd.to_string(), String::new())
}

/// Como `ubicar`, pero además reconoce un worktree de git que vive fuera de `.claude/worktrees`: un `.git` que es un
/// ARCHIVO con `gitdir: <repo>/.git/worktrees/<nombre>` lo ubica en el repo principal. Sube desde el cwd por las carpetas
/// padre hasta la raíz de la unidad, con hasta dos lecturas (`leer`, inyectada) por nivel: `.git` y `.git/HEAD`. El
/// worktree se nombra con su carpeta. Un `.git` carpeta (repo común) corta la subida; submódulos, contenido roto o
/// rutas de red caen al resultado de `ubicar`.
/// Con la marca `.claude/worktrees` no lee nada.
pub fn ubicar_con(cwd: &str, leer: &dyn Fn(&str) -> Option<String>) -> (String, String, String) {
    let base = ubicar(cwd);
    // Ya resuelto por la marca (no pide lectura), o ruta que no se toca (UNC / relativa: leerla conecta por SMB).
    if !base.2.is_empty() || !crate::uri::ruta_local_valida(cwd) {
        return base;
    }
    let normal = cwd.replace('\\', "/");
    let mut dir = normal.trim_end_matches('/');
    while !dir.is_empty() && !dir.ends_with(':') {
        if let Some(contenido) = leer(&format!("{dir}/.git")) {
            return worktree_de_gitdir(&contenido, dir).unwrap_or(base);
        }
        // Un `.git` CARPETA (repo común) lee None igual que uno ausente: su HEAD lo delata, y la subida termina acá
        // para no atribuirle el chat a un worktree de más arriba.
        if leer(&format!("{dir}/.git/HEAD")).is_some() {
            return base;
        }
        match dir.rfind('/') {
            Some(p) => dir = &dir[..p],
            None => break,
        }
    }
    base
}

/// `(proyecto, raíz del repo principal, worktree)` si el contenido de un `.git` apunta a `<repo>/.git/worktrees/<nombre>`.
fn worktree_de_gitdir(contenido: &str, dir: &str) -> Option<(String, String, String)> {
    const MARCA: &str = "/.git/worktrees/";
    let ruta = contenido.lines().next()?.strip_prefix("gitdir:")?.trim().replace('\\', "/");
    if ruta.is_empty() {
        return None;
    }
    let absoluta = if ruta.starts_with('/') || crate::uri::ruta_local_valida(&ruta) { ruta } else { normalizar(&format!("{dir}/{ruta}")) };
    // Las rutas de red no se aceptan ni como destino: el clic acabaría tocándolas.
    if !crate::uri::ruta_local_valida(&absoluta) {
        return None;
    }
    let p = absoluta.to_ascii_lowercase().find(MARCA)?; // ASCII: mismas posiciones que el original
    // El worktree se nombra con su carpeta (lo que muestra el título de VS Code), no con el nombre interno del gitdir:
    // git lo sufija ante un choque y `git worktree move` no lo cambia. El interno sólo tiene que existir.
    ubicacion_de_worktree(&absoluta[..p], &absoluta[p + MARCA.len()..]).map(|(repo, raiz, _)| (repo, raiz, ultimo_segmento(dir).to_string()))
}

/// La regla única de qué es un worktree válido, para las dos marcas (`.claude/worktrees/` y `.git/worktrees/`):
/// `(repo, raíz del repo, nombre)`. Ni el repo ni el nombre pueden faltar, y la raíz no puede ser una unidad sola.
fn ubicacion_de_worktree(raiz: &str, resto: &str) -> Option<(String, String, String)> {
    let repo = ultimo_segmento(raiz);
    let nombre = resto.split('/').next().unwrap_or("");
    if repo.is_empty() || repo.ends_with(':') || nombre.is_empty() {
        return None;
    }
    Some((repo.to_string(), raiz.to_string(), nombre.to_string()))
}

/// Resuelve `.` y `..` de una ruta con `/`.
fn normalizar(ruta: &str) -> String {
    let mut partes: Vec<&str> = vec![];
    for s in ruta.split('/') {
        match s {
            "." => {}
            ".." => {
                if partes.len() > 1 {
                    partes.pop();
                }
            }
            _ => partes.push(s),
        }
    }
    partes.join("/")
}

pub(crate) fn iniciales(nombre: &str) -> String {
    let palabras: Vec<&str> = nombre.split(|c: char| !c.is_alphabetic()).filter(|p| !p.is_empty()).collect();
    let letras: String = match palabras.as_slice() {
        [] => String::new(),
        [una] => una.chars().take(2).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    letras.to_uppercase()
}

// Modos de falla:
// - Vacío: entrada {} o sin cwd; mensaje vacío; transcript vacío.
// - Borde: resumen de 220 y 221 caracteres; nombre de una letra; cwd con barra final.
// - Ausente: sin last_assistant_message (cae al transcript); sin notification_type; sin session_id.
// - Forma incorrecta: entrada null / string; líneas JSON rotas; content string en vez de array.
// - Ignorados: idle_prompt, auth_success, eventos que no son Stop/Notification.
// - Dependencia caída: el transcript no se puede leer -> resumen vacío.
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    fn sin_archivo(_: &str) -> Option<String> {
        None
    }

    fn ctx<'a>(leer: &'a dyn Fn(&str) -> Option<String>) -> Contexto<'a> {
        Contexto { entrypoint: Some("claude-vscode"), hora: (11, 42), leer_archivo: leer, origen: Origen::Vscode, ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 }
    }

    fn base(extra: Value) -> Value {
        let mut v = json!({ "session_id": "s1", "cwd": "C:/Repos/ordenes" });
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        v
    }

    fn stop(mensaje: &str) -> Aviso {
        construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": mensaje })), &ctx(&sin_archivo)).unwrap()
    }

    #[test]
    fn stop_arma_termino_con_la_carpeta_como_proyecto() {
        let a = construir_aviso(
            &json!({ "hook_event_name": "Stop", "session_id": "s1", "cwd": "C:\\Repos\\agenda", "last_assistant_message": "Listo, agregué el filtro." }),
            &ctx(&sin_archivo),
        )
        .unwrap();
        assert_eq!(a.estado, Estado::Termino);
        assert_eq!(a.proyecto, "agenda");
        assert_eq!(a.resumen, "Listo, agregué el filtro.");
        assert_eq!(a.sesion, "s1");
        assert_eq!(a.cwd, "C:\\Repos\\agenda");
    }

    #[test]
    fn cwd_con_barra_final_toma_el_ultimo_segmento() {
        let a = construir_aviso(
            &json!({ "hook_event_name": "Stop", "session_id": "s2", "cwd": "C:/Repos/panel-clientes/", "last_assistant_message": "Hecho." }),
            &ctx(&sin_archivo),
        )
        .unwrap();
        assert_eq!(a.proyecto, "panel-clientes");
    }

    #[test]
    fn el_permission_prompt_es_un_permiso_sin_pedido_ni_botones_marcado_como_notificacion() {
        let e = base(json!({ "hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "Claude needs your permission to use PowerShell" }));
        let a = construir_aviso(&e, &ctx(&sin_archivo)).unwrap();
        assert_eq!((a.estado.clone(), a.resumen.as_str(), a.pedido, a.desde_notificacion), (Estado::Permiso, "Claude needs your permission to use PowerShell", None, true));
        assert_eq!((a.proyecto.as_str(), a.sesion.as_str()), ("ordenes", "s1"));
    }

    #[test]
    fn el_permission_prompt_sin_mensaje_o_sin_cwd_se_comporta() {
        let e = base(json!({ "hook_event_name": "Notification", "notification_type": "permission_prompt" }));
        assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)).map(|a| a.resumen), Some(String::new()));
        let e = json!({ "hook_event_name": "Notification", "notification_type": "permission_prompt", "message": "x" });
        assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)), None);
    }

    #[test]
    fn solo_la_notificacion_de_permiso_se_marca_como_notificacion() {
        assert!(!stop("ok").desde_notificacion);
        let p = construir_aviso(&permiso("Bash", json!({ "command": "ls" })), &ctx(&sin_archivo)).unwrap();
        assert!(!p.desde_notificacion);
        let q = construir_aviso(&base(json!({ "hook_event_name": "Notification", "notification_type": "elicitation_dialog", "message": "x" })), &ctx(&sin_archivo)).unwrap();
        assert!(!q.desde_notificacion);
    }

    #[test]
    fn un_aviso_viejo_sin_desde_notificacion_igual_se_lee() {
        let mut v = serde_json::to_value(stop("ok")).unwrap();
        v.as_object_mut().unwrap().remove("desde_notificacion");
        assert!(!serde_json::from_value::<Aviso>(v).unwrap().desde_notificacion);
    }

    fn permiso(herramienta: &str, entrada: Value) -> Value {
        base(json!({ "hook_event_name": "PermissionRequest", "tool_name": herramienta, "tool_input": entrada, "permission_mode": "default" }))
    }

    #[test]
    fn permission_request_de_bash_es_permiso_con_el_comando_y_botones() {
        let a = construir_aviso(&permiso("Bash", json!({ "command": "git push origin main", "description": "sube" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!((a.estado.clone(), a.resumen.as_str(), a.proyecto.as_str(), a.sesion.as_str()), (Estado::Permiso, "git push origin main", "ordenes", "s1"));
        assert_eq!(a.pedido, Some(Pedido { id: 1, botones: true, completa: true, espera_segundos: 300 }));
    }

    #[test]
    fn permission_request_de_una_edicion_muestra_la_ruta() {
        let a = construir_aviso(&permiso("Edit", json!({ "file_path": "C:/r/ordenes/src/a.rs", "old_string": "x" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!(a.resumen, "C:/r/ordenes/src/a.rs");
        assert!(a.pedido.is_some_and(|p| p.botones));
    }

    #[test]
    fn el_comando_conserva_su_sintaxis_aunque_parezca_markdown() {
        let a = construir_aviso(&permiso("Bash", json!({ "command": "echo `date` *.rs > out_1.txt" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!(a.resumen, "echo `date` *.rs > out_1.txt");
    }

    #[test]
    fn preguntas_y_planes_van_sin_botones() {
        for h in ["AskUserQuestion", "ExitPlanMode"] {
            let a = construir_aviso(&permiso(h, json!({ "questions": [] })), &ctx(&sin_archivo)).unwrap();
            assert_eq!(a.estado, Estado::Permiso, "{h}");
            assert!(a.pedido.is_some_and(|p| !p.botones), "{h}");
        }
    }

    #[test]
    fn sin_nombre_de_herramienta_ni_entrada_avisa_sin_botones() {
        let e = base(json!({ "hook_event_name": "PermissionRequest" }));
        let a = construir_aviso(&e, &ctx(&sin_archivo)).unwrap();
        assert_eq!((a.resumen.as_str(), a.pedido.map(|p| p.botones)), ("una herramienta", Some(false)));
        let a = construir_aviso(&permiso("Bash", Value::Null), &ctx(&sin_archivo)).unwrap();
        assert_eq!((a.resumen.as_str(), a.pedido.map(|p| p.botones)), ("Bash", Some(true)));
    }

    #[test]
    fn un_comando_enorme_se_recorta_para_la_tarjeta() {
        let a = construir_aviso(&permiso("Bash", json!({ "command": "x".repeat(10_000) })), &ctx(&sin_archivo)).unwrap();
        assert_eq!(a.resumen.chars().count(), MAX_RESUMEN);
        assert!(a.resumen.ends_with('…'));
    }

    #[test]
    fn el_permiso_es_completo_solo_si_la_tarjeta_muestra_la_accion_entera() {
        let completa = |h: &str, e: Value| construir_aviso(&permiso(h, e), &ctx(&sin_archivo)).unwrap().pedido.unwrap().completa;
        assert!(completa("Bash", json!({ "command": "x".repeat(MAX_RESUMEN) })));
        assert!(!completa("Bash", json!({ "command": "x".repeat(MAX_RESUMEN + 1) })));
        assert!(!completa("Bash", json!({ "command": "echo ok
rm -rf ~" })));
        assert!(completa("Bash", json!({ "command": "echo ok" })));
        assert!(!completa("Bash", json!({ "command": "x ".repeat(5_000) })));
    }

    #[test]
    fn con_espera_cero_el_permiso_no_lleva_botones() {
        let c = Contexto { permiso_espera_segundos: 0, ..ctx(&sin_archivo) };
        let a = construir_aviso(&permiso("Bash", json!({ "command": "ls" })), &c).unwrap();
        assert!(a.pedido.is_some_and(|p| !p.botones));
    }

    #[test]
    fn permission_request_sin_cwd_se_ignora() {
        let e = json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": "ls" } });
        assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)), None);
    }

    #[test]
    fn solo_el_permission_request_lleva_pedido() {
        assert_eq!(stop("ok").pedido, None);
        let q = construir_aviso(&base(json!({ "hook_event_name": "Notification", "notification_type": "elicitation_dialog", "message": "x" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!(q.pedido, None);
    }

    #[test]
    fn un_aviso_viejo_sin_pedido_igual_se_lee() {
        let mut v = serde_json::to_value(stop("ok")).unwrap();
        v.as_object_mut().unwrap().remove("pedido");
        assert_eq!(serde_json::from_value::<Aviso>(v).unwrap().pedido, None);
    }

    #[test]
    fn elicitation_dialog_es_pregunta() {
        let a = construir_aviso(
            &base(json!({ "hook_event_name": "Notification", "notification_type": "elicitation_dialog", "message": "x" })),
            &ctx(&sin_archivo),
        )
        .unwrap();
        assert_eq!(a.estado, Estado::Pregunta);
    }

    #[test]
    fn stop_que_termina_en_pregunta_es_pregunta() {
        assert_eq!(stop("Encontré 37 bajas. ¿Las incluyo?\n").estado, Estado::Pregunta);
        assert_eq!(stop("**¿Sigo con el export?**").estado, Estado::Pregunta);
    }

    fn stop_con_pendientes(mensaje: &str, pendientes: Value) -> Option<Construido> {
        let e = base(json!({ "hook_event_name": "Stop", "last_assistant_message": mensaje, "background_tasks": pendientes }));
        construir(&e, &ctx(&sin_archivo))
    }

    // Modos de falla de los pendientes: calla de más (shell de servidor, lista rota, pregunta, permiso) o de menos (juez
    // todavía corriendo, solo o mezclado con un shell).
    #[test]
    fn un_stop_con_un_agente_pendiente_no_avisa() {
        for tipo in ["subagent", "workflow", "teammate"] {
            let c = stop_con_pendientes("Espero a los jueces.", json!([{ "id": "1", "type": tipo, "status": "running" }]));
            assert!(c.is_none(), "{tipo}");
        }
    }

    #[test]
    fn un_stop_con_pendientes_que_no_son_agentes_avisa() {
        for pendientes in [
            json!([{ "id": "1", "type": "shell", "command": "npm run dev" }]),
            json!([{ "id": "1", "type": "monitor" }]),
            json!([]),
            Value::Null,
            json!("subagent"),
            json!({ "type": "subagent" }),
            json!([{ "id": "1" }, { "type": 7 }, "subagent", null]),
        ] {
            let c = stop_con_pendientes("Listo.", pendientes.clone());
            assert_eq!(c.map(|c| c.aviso.estado), Some(Estado::Termino), "{pendientes}");
        }
        // Un agente entre varios shells alcanza para callar, esté donde esté.
        assert!(stop_con_pendientes("Listo.", json!([{ "type": "shell" }, { "type": "subagent" }])).is_none());
    }

    #[test]
    fn una_pregunta_o_un_permiso_con_agentes_pendientes_avisan_igual() {
        let pendientes = json!([{ "id": "1", "type": "subagent" }]);
        for mensaje in ["¿Los lanzo con sonnet?", "**¿Sigo?**"] {
            let c = stop_con_pendientes(mensaje, pendientes.clone());
            assert_eq!(c.map(|c| c.aviso.estado), Some(Estado::Pregunta), "{mensaje}");
        }
        for (extra, estado) in [
            (json!({ "hook_event_name": "PermissionRequest", "tool_name": "Bash", "tool_input": { "command": "ls" } }), Estado::Permiso),
            (json!({ "hook_event_name": "Notification", "notification_type": "elicitation_dialog", "message": "x" }), Estado::Pregunta),
        ] {
            let mut e = base(extra);
            e["background_tasks"] = pendientes.clone();
            assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)).map(|a| a.estado), Some(estado));
        }
    }

    #[test]
    fn notificaciones_sin_aviso_se_ignoran() {
        for tipo in [json!("idle_prompt"), json!("auth_success"), Value::Null] {
            let e = base(json!({ "hook_event_name": "Notification", "notification_type": tipo, "message": "x" }));
            assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)), None, "{tipo}");
        }
    }

    #[test]
    fn otro_evento_se_ignora() {
        assert_eq!(construir_aviso(&base(json!({ "hook_event_name": "PreToolUse" })), &ctx(&sin_archivo)), None);
    }

    #[test]
    fn entrada_invalida_devuelve_none() {
        for e in [Value::Null, json!("hola"), json!({}), json!({ "hook_event_name": "Stop", "session_id": "s" })] {
            assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)), None, "{e}");
        }
    }

    #[test]
    fn resumen_sin_markdown_en_una_linea() {
        assert_eq!(stop("## Listo\n\n- Agregué **el filtro** en `ventas.ts`\n- [Ver](http://x)").resumen, "Listo Agregué el filtro en ventas.ts Ver");
    }

    #[test]
    fn el_markdown_no_rompe_identificadores_ni_simbolos() {
        assert_eq!(stop("Renombré file_name.rs y __init__ en C# con snake_case_name").resumen, "Renombré file_name.rs y __init__ en C# con snake_case_name");
        assert_eq!(stop("Si a > b entonces a => b; 2*3 = 6 y el issue #42").resumen, "Si a > b entonces a => b; 2*3 = 6 y el issue #42");
        assert_eq!(stop("> cita\n### Título\n*nota* y **negrita**").resumen, "cita Título nota y negrita");
    }

    #[test]
    fn resumen_de_330_queda_entero_y_331_se_corta() {
        let t = "a".repeat(330);
        assert_eq!(stop(&t).resumen, t);
        let r = stop(&"a".repeat(331)).resumen;
        assert_eq!(r, format!("{}…", "a".repeat(329)));
        assert_eq!(r.chars().count(), 330);
    }

    #[test]
    fn el_corte_respeta_palabras_y_caracteres_multibyte() {
        assert!(stop(&"palabra ".repeat(60)).resumen.ends_with("palabra…"));
        let r = stop(&"ñ".repeat(400)).resumen;
        assert_eq!(r.chars().count(), 330);
    }

    fn transcript() -> String {
        [
            json!({ "type": "user", "message": { "content": "hola" } }).to_string(),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Primera" }] } }).to_string(),
            "{roto".to_string(),
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Bash" }] } }).to_string(),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "Última" }, { "type": "text", "text": "respuesta" }] } }).to_string(),
            String::new(),
        ]
        .join("\n")
    }

    #[test]
    fn sin_mensaje_toma_el_ultimo_texto_del_transcript() {
        let leidos = RefCell::new(vec![]);
        // Las lecturas de `.git` (resolución de worktrees) no cuentan: acá importa qué se pide del transcript.
        let leer = |p: &str| {
            if !p.ends_with("/.git") {
                leidos.borrow_mut().push(p.to_string());
            }
            Some(transcript())
        };
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "transcript_path": "C:/t.jsonl" })), &ctx(&leer)).unwrap();
        assert_eq!(*leidos.borrow(), vec!["C:/t.jsonl"]);
        assert_eq!(a.resumen, "Última respuesta");
    }

    #[test]
    fn mensaje_vacio_tambien_cae_al_transcript_y_acepta_content_string() {
        let leer = |_: &str| Some(transcript());
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "", "transcript_path": "x" })), &ctx(&leer)).unwrap();
        assert_eq!(a.resumen, "Última respuesta");
        let plano = |_: &str| Some(json!({ "type": "assistant", "message": { "content": "Texto plano" } }).to_string());
        let b = construir_aviso(&base(json!({ "hook_event_name": "Stop", "transcript_path": "x" })), &ctx(&plano)).unwrap();
        assert_eq!(b.resumen, "Texto plano");
    }

    #[test]
    fn transcript_ilegible_o_ausente_deja_resumen_vacio() {
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "transcript_path": "x" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!((a.estado, a.resumen.as_str()), (Estado::Termino, ""));
        let leyo = RefCell::new(false);
        let leer = |p: &str| {
            if !p.ends_with("/.git") {
                *leyo.borrow_mut() = true;
            }
            Some(transcript())
        };
        let b = construir_aviso(&base(json!({ "hook_event_name": "Stop" })), &ctx(&leer)).unwrap();
        assert!(!*leyo.borrow());
        assert_eq!(b.resumen, "");
    }

    #[test]
    fn iniciales() {
        for (cwd, ini) in [("C:/r/panel-clientes", "PC"), ("C:/r/agenda", "AG"), ("C:/r/x", "X"), ("C:/r/mi_app.web", "MA"), ("C:/r/Ordenes2", "OR"), ("C:/r/ñandú api", "ÑA")] {
            let e = json!({ "hook_event_name": "Stop", "session_id": "s", "cwd": cwd, "last_assistant_message": "ok" });
            assert_eq!(construir_aviso(&e, &ctx(&sin_archivo)).unwrap().iniciales, ini, "{cwd}");
        }
    }

    #[test]
    fn texto_de_cada_estado() {
        assert_eq!(Estado::Termino.texto(), "Terminó");
        assert_eq!(Estado::Permiso.texto(), "Te toca · necesita permiso");
        assert_eq!(Estado::Pregunta.texto(), "Te hizo una pregunta");
    }

    fn en(cwd: &str) -> Aviso {
        construir_aviso(&json!({ "hook_event_name": "Stop", "session_id": "s", "cwd": cwd, "last_assistant_message": "ok" }), &ctx(&sin_archivo)).unwrap()
    }

    #[test]
    fn un_worktree_de_claude_se_muestra_con_el_nombre_del_repo() {
        for cwd in [r"C:\R\pedidos-web\.claude\worktrees\diseno-facturacion", "C:/R/pedidos-web/.claude/worktrees/diseno-facturacion/"] {
            let a = en(cwd);
            assert_eq!((a.proyecto.as_str(), a.worktree.as_str(), a.iniciales.as_str()), ("pedidos-web", "diseno-facturacion", "PW"), "{cwd}");
            assert_eq!(a.carpeta.replace('\\', "/"), "C:/R/pedidos-web", "{cwd}");
            assert_eq!(a.cwd, cwd);
        }
    }

    #[test]
    fn una_subcarpeta_de_un_worktree_sigue_siendo_ese_worktree() {
        let a = en("C:/R/ordenes/.claude/worktrees/stock-zona/apps/web");
        assert_eq!((a.proyecto.as_str(), a.worktree.as_str(), a.carpeta.as_str()), ("ordenes", "stock-zona", "C:/R/ordenes"));
    }

    #[test]
    fn una_carpeta_comun_no_tiene_worktree() {
        let a = en("C:/R/agenda");
        assert_eq!((a.proyecto.as_str(), a.worktree.as_str(), a.carpeta.as_str()), ("agenda", "", "C:/R/agenda"));
        let b = en("C:/.claude/worktrees/x");
        assert_eq!((b.proyecto.as_str(), b.worktree.as_str()), ("x", ""));
    }

    #[test]
    fn el_aviso_lleva_el_origen_del_contexto() {
        for origen in [Origen::Ninguno, Origen::Ventana { hwnd: 77, titulo: "⠂ x".into() }] {
            let c = Contexto { entrypoint: Some("cli"), hora: (1, 1), leer_archivo: &sin_archivo, origen: origen.clone(), ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 };
            assert_eq!(construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "ok" })), &c).unwrap().origen, origen);
        }
    }

    #[test]
    fn hora_con_dos_digitos() {
        let c = Contexto { entrypoint: None, hora: (9, 5), leer_archivo: &sin_archivo, origen: Origen::Vscode, ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 };
        assert_eq!(construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "ok" })), &c).unwrap().hora, "09:05");
        assert_eq!(stop("ok").hora, "11:42");
    }

    #[test]
    fn abrir_chat_solo_con_extension_y_sesion_valida() {
        assert!(stop("ok").abrir_chat);
        for ep in [Some("cli"), None] {
            let c = Contexto { entrypoint: ep, hora: (1, 1), leer_archivo: &sin_archivo, origen: Origen::Vscode, ahora_ms: 0, min_turno_segundos: 0, permiso_espera_segundos: 300, id_pedido: 1 };
            assert!(!construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "ok" })), &c).unwrap().abrir_chat);
        }
        for sesion in [Value::Null, json!("a&b=c")] {
            let e = json!({ "hook_event_name": "Stop", "session_id": sesion, "cwd": "C:/r/a", "last_assistant_message": "ok" });
            assert!(!construir_aviso(&e, &ctx(&sin_archivo)).unwrap().abrir_chat);
        }
    }

    // --- duración del turno ---

    const T0: i64 = 1_796_047_392_000; // 2026-11-30T14:03:12Z

    fn pedido(ts: &str) -> String {
        json!({ "type": "user", "timestamp": ts, "message": { "content": "hacé esto" } }).to_string()
    }

    /// Stop con transcript: `ahora` en segundos después del pedido de las 14:03:12Z, y el mínimo configurado.
    fn stop_con_transcript(transcript: Option<String>, mensaje: &str, despues_s: i64, minimo: u64) -> Option<Aviso> {
        let leer = move |_: &str| transcript.clone();
        let c = Contexto { ahora_ms: T0 + despues_s * 1000, min_turno_segundos: minimo, ..ctx(&leer) };
        construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": mensaje, "transcript_path": "t.jsonl" })), &c)
    }

    #[test]
    fn un_turno_largo_avisa_con_su_duracion() {
        for (s, texto) in [(252, "Terminó en 4m 12s"), (45, "Terminó en 45s"), (3900, "Terminó en 1h 05m")] {
            let a = stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "Listo.", s, 30).unwrap();
            assert_eq!((a.estado.clone(), a.duracion_segundos), (Estado::Termino, Some(s as u64)));
            assert_eq!(a.texto_estado(), texto);
        }
    }

    fn construir_stop(transcript: Option<String>, mensaje: &str, despues_s: i64, minimo: u64) -> Option<Construido> {
        let leer = move |_: &str| transcript.clone();
        let c = Contexto { ahora_ms: T0 + despues_s * 1000, min_turno_segundos: minimo, ..ctx(&leer) };
        construir(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": mensaje, "transcript_path": "t.jsonl" })), &c)
    }

    #[test]
    fn construir_devuelve_el_turno_corto_suprimido_y_el_largo_no() {
        let t = Some(pedido("2026-11-30T14:03:12Z"));
        let corto = construir_stop(t.clone(), "Listo.", 5, 30).unwrap();
        assert_eq!((corto.suprimido, corto.inicio_ms, corto.aviso.duracion_segundos), (true, Some(T0), Some(5)));
        let largo = construir_stop(t.clone(), "Listo.", 252, 30).unwrap();
        assert_eq!((largo.suprimido, largo.inicio_ms), (false, Some(T0)));
        let pregunta = construir_stop(t, "¿Sigo?", 2, 30).unwrap();
        assert_eq!((pregunta.suprimido, pregunta.inicio_ms), (false, Some(T0)));
    }

    #[test]
    fn un_turno_corto_que_abrio_un_agente_avisa_igual() {
        // El orquestador para a un agente y te escribe en 5 s: no lo estabas mirando, así que no se silencia.
        for kind in ["task-notification", "peer"] {
            let t = json!({ "type": "user", "timestamp": "2026-11-30T14:03:12Z", "origin": { "kind": kind }, "message": { "content": "aviso" } });
            let c = construir_stop(Some(t.to_string()), "Listo.", 5, 30).unwrap();
            assert_eq!((c.suprimido, c.inicio_ms, c.aviso.duracion_segundos), (false, Some(T0), Some(5)), "{kind}");
        }
        // El mismo turno corto escrito por la persona sí se silencia.
        let humano = json!({ "type": "user", "timestamp": "2026-11-30T14:03:12Z", "origin": { "kind": "human" }, "message": { "content": "hacé esto" } });
        assert!(construir_stop(Some(humano.to_string()), "Listo.", 5, 30).unwrap().suprimido);
    }

    #[test]
    fn el_termino_tras_esperar_agentes_cuenta_desde_el_pedido_de_la_persona() {
        let humano = json!({ "type": "user", "timestamp": "2026-11-30T14:03:12Z", "origin": { "kind": "human" }, "message": { "content": "hacé esto" } });
        let edita = |ruta: &str| json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": "Edit", "input": { "file_path": ruta } }] } });
        let aviso = json!({ "type": "user", "timestamp": "2026-11-30T14:07:00Z", "origin": { "kind": "task-notification" }, "message": { "content": "terminó el agente" } });
        let t = [humano, edita("/r/a.rs"), aviso, edita("/r/b.rs")].map(|l| l.to_string()).join("\n");
        let c = construir_stop(Some(t), "Listo.", 252, 30).unwrap();
        assert_eq!((c.suprimido, c.inicio_ms), (false, Some(T0)));
        assert_eq!(c.aviso.texto_estado(), "Terminó en 4m 12s · 2 archivos");
    }

    #[test]
    fn construir_sin_transcript_no_suprime_y_no_sabe_el_inicio() {
        for t in [None, Some(String::new()), Some("{roto".to_string())] {
            let c = construir_stop(t, "Listo.", 5, 30).unwrap();
            assert_eq!((c.suprimido, c.inicio_ms), (false, None));
        }
        let e = base(json!({ "hook_event_name": "Notification", "notification_type": "idle_prompt" }));
        assert!(construir(&e, &ctx(&sin_archivo)).is_none());
    }

    #[test]
    fn un_turno_mas_corto_que_el_minimo_no_avisa() {
        assert_eq!(stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "Listo.", 29, 30), None);
        assert_eq!(stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "Listo.", 0, 30), None);
    }

    #[test]
    fn justo_en_el_minimo_avisa() {
        assert!(stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "Listo.", 30, 30).is_some());
        assert!(stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "Listo.", 0, 0).is_some());
    }

    #[test]
    fn la_pregunta_avisa_siempre_aunque_el_turno_sea_corto() {
        let a = stop_con_transcript(Some(pedido("2026-11-30T14:03:12Z")), "¿Sigo?", 2, 30).unwrap();
        assert_eq!((a.estado, a.duracion_segundos), (Estado::Pregunta, None));
    }

    #[test]
    fn las_notificaciones_avisan_siempre_aunque_el_turno_sea_corto() {
        let leer = |_: &str| Some(pedido("2026-11-30T14:03:12Z"));
        let c = Contexto { ahora_ms: T0 + 1000, min_turno_segundos: 30, ..ctx(&leer) };
        for tipo in ["elicitation_dialog"] {
            let e = base(json!({ "hook_event_name": "Notification", "notification_type": tipo, "message": "x", "transcript_path": "t.jsonl" }));
            assert!(construir_aviso(&e, &c).is_some_and(|a| a.duracion_segundos.is_none()), "{tipo}");
        }
    }

    #[test]
    fn si_no_se_sabe_la_duracion_avisa_igual_sin_duracion() {
        let casos: Vec<(&str, Option<String>, i64)> = vec![
            ("sin transcript legible", None, 5),
            ("transcript vacío", Some(String::new()), 5),
            ("sin pedidos", Some(json!({ "type": "assistant", "timestamp": "2026-11-30T14:03:12Z" }).to_string()), 5),
            ("solo tool_result", Some(json!({ "type": "user", "timestamp": "2026-11-30T14:03:12Z", "message": { "content": [{ "type": "tool_result" }] } }).to_string()), 5),
            ("timestamp basura", Some(pedido("ayer a la tarde")), 5),
            ("timestamp con offset", Some(pedido("2026-11-30T11:03:12-03:00")), 5),
            ("pedido en el futuro", Some(pedido("2026-11-30T14:03:12Z")), -60),
            ("líneas rotas", Some("{roto\n\u{0}\n".into()), 5),
        ];
        for (caso, transcript, s) in casos {
            let a = stop_con_transcript(transcript, "Listo.", s, 30).unwrap_or_else(|| panic!("{caso}: no avisó"));
            assert_eq!((a.estado.clone(), a.duracion_segundos), (Estado::Termino, None), "{caso}");
            assert_eq!(a.texto_estado(), "Terminó", "{caso}");
        }
    }

    #[test]
    fn sin_transcript_path_avisa_sin_duracion() {
        let c = Contexto { ahora_ms: T0 + 1000, min_turno_segundos: 30, ..ctx(&sin_archivo) };
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "Listo." })), &c).unwrap();
        assert_eq!(a.duracion_segundos, None);
    }

    #[test]
    fn el_transcript_se_lee_una_sola_vez_para_resumen_y_duracion() {
        let lecturas = RefCell::new(0);
        let leer = |p: &str| {
            if !p.ends_with("/.git") {
                *lecturas.borrow_mut() += 1;
            }
            Some([pedido("2026-11-30T14:00:00Z"), json!({ "type": "assistant", "message": { "content": "Resumen del transcript" } }).to_string()].join("\n"))
        };
        let c = Contexto { ahora_ms: T0 + 60_000, min_turno_segundos: 30, ..ctx(&leer) };
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "transcript_path": "t.jsonl" })), &c).unwrap();
        assert_eq!((*lecturas.borrow(), a.resumen.as_str(), a.duracion_segundos), (1, "Resumen del transcript", Some(252)));
    }

    #[test]
    fn un_aviso_viejo_sin_duracion_igual_se_lee() {
        let a = stop("ok");
        let mut v = serde_json::to_value(&a).unwrap();
        v.as_object_mut().unwrap().remove("duracion_segundos");
        let leido: Aviso = serde_json::from_value(v).unwrap();
        assert_eq!(leido.duracion_segundos, None);
        let con: Aviso = serde_json::from_str(&serde_json::to_string(&Aviso { duracion_segundos: Some(7), ..a.clone() }).unwrap()).unwrap();
        assert_eq!(con.duracion_segundos, Some(7));
    }

    #[test]
    fn texto_de_estado_sin_duracion_es_el_de_siempre() {
        assert_eq!(stop("ok").texto_estado(), "Terminó");
        let p = Aviso { estado: Estado::Pregunta, duracion_segundos: Some(90), ..stop("ok") };
        assert_eq!(p.texto_estado(), "Te hizo una pregunta"); // la duración solo se muestra en "Terminó"
    }

    // --- resultado del turno y archivos tocados ---

    fn uso(nombre: &str, ruta: &str) -> String {
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "name": nombre, "input": { "file_path": ruta } }] } }).to_string()
    }
    fn res(error: bool) -> String {
        json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "is_error": error }] } }).to_string()
    }
    fn stop_de(lineas: &[String], mensaje: &str) -> Aviso {
        let mut t = vec![pedido("2026-11-30T14:03:12Z")];
        t.extend_from_slice(lineas);
        stop_con_transcript(Some(t.join("\n")), mensaje, 252, 30).unwrap()
    }

    #[test]
    fn un_turno_que_termina_bien_tiene_resultado_ok_y_cuenta_archivos() {
        let a = stop_de(&[uso("Edit", "/r/a.rs"), res(false), uso("Write", "/r/b.rs"), res(false)], "Listo.");
        assert_eq!((a.resultado, a.archivos), (Some(Resultado::Ok), Some(2)));
        assert_eq!(a.texto_estado(), "Terminó en 4m 12s · 2 archivos");
    }

    #[test]
    fn un_turno_sin_herramientas_es_ok_y_sin_sufijo_de_archivos() {
        let a = stop_de(&[], "Listo.");
        assert_eq!((a.resultado, a.archivos), (Some(Resultado::Ok), Some(0)));
        assert_eq!(a.texto_estado(), "Terminó en 4m 12s");
    }

    #[test]
    fn si_el_ultimo_resultado_es_error_el_turno_fallo() {
        let a = stop_de(&[uso("Edit", "/r/a.rs"), res(false), uso("Bash", "x"), res(true)], "No pude.");
        assert_eq!(a.resultado, Some(Resultado::Fallo));
        let recuperado = stop_de(&[uso("Bash", "x"), res(true), uso("Bash", "x"), res(false)], "Listo.");
        assert_eq!(recuperado.resultado, Some(Resultado::Ok));
    }

    #[test]
    fn la_pregunta_le_gana_al_fallo_y_al_ok() {
        for lineas in [vec![uso("Bash", "x"), res(true)], vec![uso("Edit", "/r/a.rs"), res(false)], vec![]] {
            let a = stop_de(&lineas, "¿Sigo?");
            assert_eq!((a.estado, a.resultado), (Estado::Pregunta, Some(Resultado::Pregunta)));
        }
        let con_archivos = stop_de(&[uso("Edit", "/r/a.rs"), res(false)], "¿Sigo?");
        assert_eq!(con_archivos.texto_estado(), "Te hizo una pregunta · 1 archivo");
    }

    #[test]
    fn un_archivo_va_en_singular() {
        assert_eq!(stop_de(&[uso("Edit", "/r/a.rs"), uso("Edit", "/r/a.rs")], "Listo.").texto_estado(), "Terminó en 4m 12s · 1 archivo");
    }

    #[test]
    fn sin_duracion_el_sufijo_de_archivos_igual_se_muestra() {
        let a = Aviso { duracion_segundos: None, archivos: Some(3), ..stop("ok") };
        assert_eq!(a.texto_estado(), "Terminó · 3 archivos");
    }

    #[test]
    fn un_transcript_ilegible_o_sin_pedido_no_da_resultado_ni_archivos() {
        let sin_pedido = json!({ "type": "assistant", "message": { "content": [] } }).to_string();
        for transcript in [None, Some(String::new()), Some("{roto".to_string()), Some(sin_pedido)] {
            let a = stop_con_transcript(transcript.clone(), "Listo.", 252, 30).map_or_else(|| stop("Listo."), |a| a);
            assert_eq!((a.resultado, a.archivos), (None, None), "{transcript:?}");
            assert_eq!(a.texto_estado().contains("archivo"), false);
        }
        let c = Contexto { ahora_ms: T0 + 1000, min_turno_segundos: 0, ..ctx(&sin_archivo) };
        let a = construir_aviso(&base(json!({ "hook_event_name": "Stop", "last_assistant_message": "Listo." })), &c).unwrap();
        assert_eq!((a.resultado, a.archivos), (None, None));
    }

    #[test]
    fn las_notificaciones_no_llevan_resultado_ni_archivos() {
        let leer = |_: &str| Some([pedido("2026-11-30T14:03:12Z"), uso("Edit", "/r/a.rs"), res(true)].join("\n"));
        let c = Contexto { ahora_ms: T0 + 60_000, ..ctx(&leer) };
        for tipo in ["elicitation_dialog"] {
            let e = base(json!({ "hook_event_name": "Notification", "notification_type": tipo, "message": "x", "transcript_path": "t.jsonl" }));
            let a = construir_aviso(&e, &c).unwrap();
            assert_eq!((a.resultado, a.archivos), (None, None), "{tipo}");
        }
    }

    #[test]
    fn un_aviso_viejo_sin_resultado_ni_archivos_igual_se_lee() {
        let mut v = serde_json::to_value(stop("ok")).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("resultado");
        o.remove("archivos");
        let leido: Aviso = serde_json::from_value(v).unwrap();
        assert_eq!((leido.resultado, leido.archivos), (None, None));
        let con = Aviso { resultado: Some(Resultado::Fallo), archivos: Some(4), ..stop("ok") };
        let ida_y_vuelta: Aviso = serde_json::from_str(&serde_json::to_string(&con).unwrap()).unwrap();
        assert_eq!(ida_y_vuelta, con);
    }

    #[test]
    fn el_toast_marca_solo_el_fallo_y_el_ok() {
        for (r, marca) in [(Some(Resultado::Fallo), "✗ "), (Some(Resultado::Ok), "✓ "), (Some(Resultado::Pregunta), ""), (None, "")] {
            assert_eq!(Aviso { resultado: r, ..stop("ok") }.marca_texto(), marca, "{r:?}");
        }
    }

    #[test]
    fn el_permiso_guarda_el_nombre_de_la_herramienta_y_los_demas_avisos_no() {
        let a = construir_aviso(&permiso("Bash", json!({ "command": "rm -rf /" })), &ctx(&sin_archivo)).unwrap();
        assert_eq!(a.herramienta, "Bash");
        let b = construir_aviso(&permiso("mcp__git__push", Value::Null), &ctx(&sin_archivo)).unwrap();
        assert_eq!(b.herramienta, "mcp__git__push");
        assert_eq!(construir_aviso(&base(json!({ "hook_event_name": "PermissionRequest" })), &ctx(&sin_archivo)).unwrap().herramienta, "");
        assert_eq!(stop("ok").herramienta, "");
    }

    #[test]
    fn un_aviso_viejo_sin_herramienta_igual_se_lee() {
        let mut v = serde_json::to_value(stop("ok")).unwrap();
        v.as_object_mut().unwrap().remove("herramienta");
        assert_eq!(serde_json::from_value::<Aviso>(v).unwrap().herramienta, "");
    }

    // --- agente (Claude Code u opencode) ---

    #[test]
    fn el_agente_viaja_con_su_nombre_y_un_aviso_viejo_es_de_claude_code() {
        assert_eq!(serde_json::to_value(Agente::ClaudeCode).unwrap(), json!("claude-code"));
        assert_eq!(serde_json::to_value(Agente::Opencode).unwrap(), json!("opencode"));
        let a = stop("ok");
        assert_eq!(a.agente, Agente::ClaudeCode);
        let mut v = serde_json::to_value(&a).unwrap();
        v.as_object_mut().unwrap().remove("agente");
        assert_eq!(serde_json::from_value::<Aviso>(v).unwrap().agente, Agente::ClaudeCode);
        let o = Aviso { agente: Agente::Opencode, ..a };
        assert_eq!(serde_json::from_str::<Aviso>(&serde_json::to_string(&o).unwrap()).unwrap().agente, Agente::Opencode);
    }

    #[test]
    fn la_etiqueta_de_opencode_va_al_final_del_estado_y_claude_no_la_lleva() {
        let o = |a: Aviso| Aviso { agente: Agente::Opencode, ..a };
        assert_eq!(o(stop("ok")).texto_estado(), "Terminó · opencode");
        let con = Aviso { duracion_segundos: Some(252), archivos: Some(2), ..stop("ok") };
        assert_eq!(o(con.clone()).texto_estado(), "Terminó en 4m 12s · 2 archivos · opencode");
        assert_eq!(con.texto_estado(), "Terminó en 4m 12s · 2 archivos");
        assert_eq!(o(Aviso { estado: Estado::Permiso, ..stop("ok") }).texto_estado(), "Te toca · necesita permiso · opencode");
        assert_eq!(o(Aviso { estado: Estado::Pregunta, ..stop("ok") }).texto_estado(), "Te hizo una pregunta · opencode");
    }

    // --- ubicar_con: worktrees fuera de .claude/worktrees ---
    const GITDIR: &str = "gitdir: E:/Users/Muli/Documents/Proyectos/pan-comido-mvp/.git/worktrees/diseno-sistema\n";
    fn esperado() -> (String, String, String) {
        ("pan-comido-mvp".into(), "E:/Users/Muli/Documents/Proyectos/pan-comido-mvp".into(), "diseno-sistema".into())
    }
    /// Lector falso: solo conoce `archivos` (un directorio o un archivo ausente leen `None`) y anota cada lectura.
    fn lector<'a>(archivos: Vec<(&'a str, &'a str)>, llamadas: &'a RefCell<Vec<String>>) -> impl Fn(&str) -> Option<String> + 'a {
        move |r| {
            llamadas.borrow_mut().push(r.to_string());
            archivos.iter().find(|(k, _)| *k == r).map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn worktree_externo_se_resuelve_al_repo_principal() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/diseno-sistema/.git", GITDIR)], &ll);
        assert_eq!(ubicar_con(r"E:\tmp\diseno-sistema", &l), esperado());
        let ll2 = RefCell::new(vec![]);
        let l2 = lector(vec![("D:/w/otro/.git", "gitdir: C:/r/mi-repo/.git/worktrees/otro")], &ll2);
        assert_eq!(ubicar_con("D:/w/otro", &l2), ("mi-repo".into(), "C:/r/mi-repo".into(), "otro".into()));
    }

    #[test]
    fn subcarpeta_del_worktree_sube_hasta_el_git() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/diseno-sistema/.git", GITDIR)], &ll);
        assert_eq!(ubicar_con(r"E:\tmp\diseno-sistema\src\app", &l), esperado());
        // Por nivel sin `.git` archivo: `.git` y `.git/HEAD` (para no saltar por encima de un repo común).
        assert_eq!(ll.borrow().len(), 5, "dos lecturas por nivel vacío: {:?}", ll.borrow());
    }

    #[test]
    fn un_repo_comun_anidado_en_un_worktree_no_sube_al_de_afuera() {
        // `vendor/lib` es un clon con su `.git` CARPETA (se ve por su HEAD) dentro del worktree `wt`.
        let afuera = ("E:/tmp/wt/.git", "gitdir: E:/r/principal/.git/worktrees/wt");
        for (cwd, head) in [("E:/tmp/wt/vendor/lib", "E:/tmp/wt/vendor/lib/.git/HEAD"), ("E:/tmp/wt/vendor/lib/src", "E:/tmp/wt/vendor/lib/.git/HEAD")] {
            for contenido in ["ref: refs/heads/main\n", ""] {
                let ll = RefCell::new(vec![]);
                let l = lector(vec![afuera, (head, contenido)], &ll);
                assert_eq!(ubicar_con(cwd, &l), ubicar(cwd), "{cwd} / {contenido:?}");
                assert!(!ll.borrow().iter().any(|r| r == "E:/tmp/wt/.git"), "subió de más: {:?}", ll.borrow());
            }
        }
    }

    #[test]
    fn el_worktree_se_nombra_con_su_carpeta_y_no_con_el_nombre_interno() {
        // git sufija el nombre interno ante un choque, y `git worktree move` no lo cambia: el título de VS Code
        // muestra la carpeta.
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/diseno-sistema-2/.git", "gitdir: E:/r/principal/.git/worktrees/diseno-sistema1")], &ll);
        assert_eq!(ubicar_con("E:/tmp/diseno-sistema-2", &l), ("principal".into(), "E:/r/principal".into(), "diseno-sistema-2".into()));
        let ll2 = RefCell::new(vec![]);
        let l2 = lector(vec![("E:/tmp/movido/.git", "gitdir: E:/r/principal/.git/worktrees/viejo")], &ll2);
        assert_eq!(ubicar_con(r"E:\tmp\movido\src", &l2), ("principal".into(), "E:/r/principal".into(), "movido".into()));
    }

    #[test]
    fn gitdir_con_barras_invertidas_y_mayusculas_distintas() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/x/.git", r"gitdir: E:\Users\Muli\pan-comido-mvp\.GIT\Worktrees\diseno-sistema")], &ll);
        assert_eq!(ubicar_con("E:/tmp/x", &l), ("pan-comido-mvp".into(), "E:/Users/Muli/pan-comido-mvp".into(), "x".into()));
    }

    #[test]
    fn gitdir_relativo_se_resuelve_contra_la_carpeta_del_git() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/wt/.git", "gitdir: ../repos/principal/.git/worktrees/wt")], &ll);
        assert_eq!(ubicar_con("E:/tmp/wt", &l), ("principal".into(), "E:/tmp/repos/principal".into(), "wt".into()));
    }

    #[test]
    fn submodulo_queda_como_antes() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/r/sub/.git", "gitdir: E:/r/.git/modules/sub")], &ll);
        assert_eq!(ubicar_con("E:/r/sub", &l), ubicar("E:/r/sub"));
    }

    #[test]
    fn git_directorio_o_ilegible_cae_al_comportamiento_actual() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![], &ll); // un directorio .git lee None
        assert_eq!(ubicar_con("E:/tmp/diseno-sistema", &l), ubicar("E:/tmp/diseno-sistema"));
    }

    #[test]
    fn contenido_malformado_cae_al_comportamiento_actual() {
        let malos = ["", "gitdir:", "gitdir:   \n", "E:/r/.git/worktrees/x", "gitdir: E:/r/.git/worktrees/", "gitdir: E:/r/.git/worktrees", r"gitdir: \\srv/r/.git/worktrees/x"];
        for malo in malos {
            let ll = RefCell::new(vec![]);
            let l = lector(vec![("E:/tmp/w/.git", malo)], &ll);
            assert_eq!(ubicar_con("E:/tmp/w", &l), ubicar("E:/tmp/w"), "{malo:?}");
        }
    }

    #[test]
    fn cwd_de_red_o_relativo_nunca_lee() {
        for cwd in [r"\\srv\share\wt", "//srv/share/wt", "relativa/wt"] {
            let ll = RefCell::new(vec![]);
            let l = lector(vec![("//srv/share/wt/.git", GITDIR)], &ll);
            assert_eq!(ubicar_con(cwd, &l), ubicar(cwd), "{cwd}");
            assert!(ll.borrow().is_empty(), "{cwd}: {:?}", ll.borrow());
        }
    }

    #[test]
    fn gitdir_de_red_se_ignora() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![("E:/tmp/w/.git", "gitdir: //srv/r/.git/worktrees/x")], &ll);
        assert_eq!(ubicar_con("E:/tmp/w", &l), ubicar("E:/tmp/w"));
    }

    #[test]
    fn la_marca_claude_worktrees_no_lee() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![], &ll);
        assert_eq!(ubicar_con("E:/r/app/.claude/worktrees/rama", &l), ("app".into(), "E:/r/app".into(), "rama".into()));
        assert!(ll.borrow().is_empty());
    }

    #[test]
    fn la_subida_termina_en_la_raiz_de_la_unidad() {
        let ll = RefCell::new(vec![]);
        let l = lector(vec![], &ll);
        assert_eq!(ubicar_con(r"C:\", &l), ubicar(r"C:\"));
        assert_eq!(ubicar_con(r"C:\a\b", &l), ubicar(r"C:\a\b"));
        assert!(ll.borrow().len() <= 4, "{:?}", ll.borrow());
    }

    #[test]
    fn construir_con_worktree_externo_usa_el_repo_principal() {
        let leer = |r: &str| (r == "E:/tmp/diseno-sistema/.git").then(|| GITDIR.to_string());
        let c = ctx(&leer);
        let entrada = json!({"hook_event_name":"Stop","cwd":r"E:\tmp\diseno-sistema","last_assistant_message":"listo","session_id":"s"});
        let a = construir_aviso(&entrada, &c).unwrap();
        assert_eq!((a.proyecto, a.carpeta, a.worktree), esperado());
    }
}
