//! Aviso al celular (ntfy): cuándo conviene mandarlo, qué dice y a dónde va. Todo puro: el reloj, la inactividad y
//! la pantalla bloqueada entran de afuera. Nunca viaja el resumen del chat, solo el estado.

use crate::aviso::{Aviso, Estado};
use crate::preferencias::Preferencias;
use crate::servidor::{self, Servidor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    Permiso,
    Pregunta,
}

/// Lo que el aviso al celular necesita saber de una espera (el chat bloqueado esperando por vos).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Espera {
    pub tipo: Tipo,
    /// Nombre de la herramienta que pide permiso; vacío si no se sabe.
    pub herramienta: String,
    /// Ya se mandó el aviso de esta espera: una espera avisa una sola vez.
    pub empujada: bool,
}

/// La espera que representa un aviso; None si no deja a Claude esperando por vos ("Terminó").
pub fn espera_de(aviso: &Aviso) -> Option<Espera> {
    let tipo = match aviso.estado {
        Estado::Termino => return None,
        Estado::Pregunta => Tipo::Pregunta,
        // Estas herramientas piden una respuesta o una aprobación del plan, no un permiso de ejecución.
        Estado::Permiso if HERRAMIENTAS_DE_PREGUNTA.contains(&aviso.herramienta.as_str()) => Tipo::Pregunta,
        Estado::Permiso => Tipo::Permiso,
    };
    Some(Espera { tipo, herramienta: aviso.herramienta.clone(), empujada: false })
}

const HERRAMIENTAS_DE_PREGUNTA: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

/// Si estás frente a la PC. `inactivo_ms` None: no se pudo medir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presencia {
    pub inactivo_ms: Option<u64>,
    pub bloqueada: bool,
}

/// ¿Hay que mandar el aviso? Espera sin atender hace `sin_atender_minutos` y vos ausente (inactivo `ausente_minutos`
/// o pantalla bloqueada). Una vez por espera.
pub fn debe_empujar(desde_ms: u64, espera: &Espera, ahora_ms: u64, presencia: Presencia, p: &Preferencias) -> bool {
    if espera.empujada || ahora_ms.saturating_sub(desde_ms) < p.sin_atender_minutos.saturating_mul(MS_POR_MINUTO) {
        return false;
    }
    presencia.bloqueada || presencia.inactivo_ms.is_some_and(|i| i >= p.ausente_minutos.saturating_mul(MS_POR_MINUTO))
}

const MS_POR_MINUTO: u64 = 60_000;
const MAX_PROYECTO: usize = 40;
const MAX_HERRAMIENTA: usize = 64;
/// Bytes de texto por palabra codificada: 45 bytes dan 60 caracteres base64, y con los 12 del marco quedan 72 (el RFC permite 75).
const BYTES_POR_PALABRA: usize = 45;

/// Lo que se manda. `titulo` va en claro: para el encabezado HTTP se pasa por `codificar_cabecera`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Push {
    pub titulo: String,
    pub cuerpo: String,
    pub prioridad: u8,
    pub etiquetas: &'static str,
}

fn proyecto_legible(proyecto: &str) -> String {
    let limpio: String = proyecto.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let limpio = limpio.trim();
    if limpio.is_empty() {
        "Claude Code".into()
    } else if limpio.chars().count() > MAX_PROYECTO {
        format!("{}…", limpio.chars().take(MAX_PROYECTO).collect::<String>())
    } else {
        limpio.to_string()
    }
}

/// El nombre de la herramienta solo si parece un identificador: viene de afuera y va a un mensaje.
fn herramienta_nombrable(nombre: &str) -> bool {
    (1..=MAX_HERRAMIENTA).contains(&nombre.len()) && nombre.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c))
}

pub fn mensaje(proyecto: &str, espera: &Espera) -> Push {
    let (cuerpo, prioridad) = match espera.tipo {
        Tipo::Permiso if herramienta_nombrable(&espera.herramienta) => (format!("Necesita permiso para {}", espera.herramienta), 4),
        Tipo::Permiso => ("Necesita permiso".to_string(), 4),
        Tipo::Pregunta => ("Te hizo una pregunta".to_string(), 3),
    };
    Push { titulo: format!("{} · Te toca", proyecto_legible(proyecto)), cuerpo, prioridad, etiquetas: "computer" }
}

/// Valor de encabezado seguro: ASCII tal cual, el resto como palabras codificadas RFC 2047.
pub fn codificar_cabecera(texto: &str) -> String {
    if texto.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) {
        return texto.to_string();
    }
    let mut palabras: Vec<String> = vec![];
    let mut trozo = String::new();
    for c in texto.chars().filter(|c| !c.is_control()) {
        if trozo.len() + c.len_utf8() > BYTES_POR_PALABRA {
            palabras.push(palabra(&trozo));
            trozo.clear();
        }
        trozo.push(c);
    }
    if !trozo.is_empty() {
        palabras.push(palabra(&trozo));
    }
    palabras.join(" ")
}

fn palabra(trozo: &str) -> String {
    format!("=?UTF-8?B?{}?=", base64(trozo.as_bytes()))
}

fn base64(datos: &[u8]) -> String {
    const ALFABETO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut salida = String::with_capacity(datos.len().div_ceil(3) * 4);
    for grupo in datos.chunks(3) {
        let bits = grupo.iter().enumerate().fold(0u32, |a, (i, b)| a | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            salida.push(if i <= grupo.len() { ALFABETO[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    salida
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Topico {
    /// Sin tópico: la función está apagada, en silencio.
    Ninguno,
    Valido(String),
    Invalido,
}

fn validar_topico(t: &str) -> Topico {
    if (1..=64).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Topico::Valido(t.to_string())
    } else {
        Topico::Invalido
    }
}

/// Tópico de los ajustes; si no, la primera línea del archivo; si no, ninguno.
pub fn resolver_topico(ajuste: Option<&str>, archivo: Option<&str>) -> Topico {
    let del_archivo = || archivo.and_then(|a| a.trim_start_matches('\u{feff}').lines().next());
    match ajuste.map(str::trim).filter(|t| !t.is_empty()).or_else(|| del_archivo().map(str::trim).filter(|t| !t.is_empty())) {
        Some(t) => validar_topico(t),
        None => Topico::Ninguno,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destino {
    pub servidor: Servidor,
    pub topico: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Configuracion {
    Apagada,
    Activa(Destino),
    /// Qué está mal, sin repetir el tópico (es privado).
    Invalida(&'static str),
}

pub fn configurar(p: &Preferencias, archivo_topico: Option<&str>) -> Configuracion {
    match resolver_topico(p.ntfy_topico.as_deref(), archivo_topico) {
        Topico::Ninguno => Configuracion::Apagada,
        Topico::Invalido => Configuracion::Invalida("el tópico de ntfy no es válido (1 a 64 caracteres: letras, números, - y _)"),
        Topico::Valido(topico) => match servidor::parsear(&p.ntfy_servidor) {
            Some(servidor) => Configuracion::Activa(Destino { servidor, topico }),
            None => Configuracion::Invalida("ntfy_servidor no es una URL http(s) válida"),
        },
    }
}

/// Milisegundos desde la última entrada del usuario, con la cuenta del reloj de Windows (da la vuelta a los 49 días).
pub fn ms_inactivo(ahora_tick: u32, ultima_entrada: u32) -> u64 {
    u64::from(ahora_tick.wrapping_sub(ultima_entrada))
}

/// ¿El servidor aceptó el aviso? Solo los 2xx.
pub fn http_ok(codigo: u32) -> bool {
    (200..300).contains(&codigo)
}

// Modos de falla:
// - Antes de `sin_atender_minutos` nunca avisa; justo en el límite sí. Reloj hacia atrás -> no.
// - Presente (inactivo < `ausente_minutos`) y desbloqueado -> no. Bloqueado cuenta como ausente aunque haya input reciente.
// - Inactividad desconocida -> solo avisa si la pantalla está bloqueada. Ya empujada -> nunca otra vez.
// - Push: solo el estado y el nombre de la herramienta; una herramienta rara (espacios, control, larguísima) se omite.
// - Encabezado: ASCII intacto; ñ y emoji en palabras RFC 2047 de <= 75 caracteres; sin CR/LF aunque el nombre los traiga.
// - Tópico: ajustes > archivo (primera línea, sin BOM ni espacios) > ninguno; vacío -> ninguno; fuera de [A-Za-z0-9_-]{1,64} -> inválido.
// - Servidor inválido -> configuración inválida (con tópico válido); sin tópico se apaga sin mirar el servidor.
#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    fn prefs(sin_atender: u64, ausente: u64) -> Preferencias {
        Preferencias { sin_atender_minutos: sin_atender, ausente_minutos: ausente, ..Preferencias::default() }
    }

    fn espera(tipo: Tipo, herramienta: &str) -> Espera {
        Espera { tipo, herramienta: herramienta.into(), empujada: false }
    }

    fn ausente(ms: u64) -> Presencia {
        Presencia { inactivo_ms: Some(ms), bloqueada: false }
    }

    // --- decisión ---

    #[test]
    fn avisa_con_espera_larga_y_persona_ausente() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(debe_empujar(0, &e, 5 * MIN, ausente(5 * MIN), &prefs(5, 5)));
        assert!(debe_empujar(1_000, &espera(Tipo::Pregunta, ""), 20 * MIN, ausente(30 * MIN), &prefs(5, 5)));
    }

    #[test]
    fn la_espera_corta_no_avisa_y_el_limite_exacto_si() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(!debe_empujar(0, &e, 5 * MIN - 1, ausente(60 * MIN), &prefs(5, 5)));
        assert!(debe_empujar(0, &e, 5 * MIN, ausente(60 * MIN), &prefs(5, 5)));
        assert!(!debe_empujar(0, &e, 0, ausente(60 * MIN), &prefs(5, 5)));
    }

    #[test]
    fn la_persona_que_volvio_no_recibe_aviso_y_el_limite_exacto_de_ausencia_si() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(!debe_empujar(0, &e, 10 * MIN, ausente(5 * MIN - 1), &prefs(5, 5)));
        assert!(debe_empujar(0, &e, 10 * MIN, ausente(5 * MIN), &prefs(5, 5)));
        assert!(!debe_empujar(0, &e, 10 * MIN, ausente(0), &prefs(5, 5)));
    }

    #[test]
    fn la_pantalla_bloqueada_cuenta_como_ausente() {
        let e = espera(Tipo::Pregunta, "");
        let bloqueada = |inactivo_ms| Presencia { inactivo_ms, bloqueada: true };
        assert!(debe_empujar(0, &e, 5 * MIN, bloqueada(Some(0)), &prefs(5, 5)));
        assert!(debe_empujar(0, &e, 5 * MIN, bloqueada(None), &prefs(5, 5)));
        // bloqueada pero la espera todavía es corta: no.
        assert!(!debe_empujar(0, &e, 5 * MIN - 1, bloqueada(None), &prefs(5, 5)));
    }

    #[test]
    fn sin_poder_medir_la_inactividad_y_desbloqueada_no_avisa() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(!debe_empujar(0, &e, 60 * MIN, Presencia { inactivo_ms: None, bloqueada: false }, &prefs(5, 5)));
    }

    #[test]
    fn una_espera_ya_empujada_no_vuelve_a_avisar() {
        let e = Espera { empujada: true, ..espera(Tipo::Permiso, "Bash") };
        assert!(!debe_empujar(0, &e, 60 * MIN, ausente(60 * MIN), &prefs(5, 5)));
    }

    #[test]
    fn reloj_hacia_atras_no_avisa() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(!debe_empujar(10 * MIN, &e, 2 * MIN, ausente(60 * MIN), &prefs(5, 5)));
    }

    #[test]
    fn con_umbrales_en_cero_avisa_enseguida() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(debe_empujar(7, &e, 7, ausente(0), &prefs(0, 0)));
    }

    #[test]
    fn respeta_los_umbrales_de_las_preferencias() {
        let e = espera(Tipo::Permiso, "Bash");
        assert!(!debe_empujar(0, &e, 9 * MIN, ausente(60 * MIN), &prefs(10, 5)));
        assert!(debe_empujar(0, &e, 10 * MIN, ausente(60 * MIN), &prefs(10, 5)));
        assert!(!debe_empujar(0, &e, 10 * MIN, ausente(2 * MIN), &prefs(10, 3)));
    }

    // --- mensaje ---

    #[test]
    fn permiso_dice_la_herramienta_con_prioridad_alta() {
        let m = mensaje("ordenes", &espera(Tipo::Permiso, "Bash"));
        assert_eq!((m.titulo.as_str(), m.cuerpo.as_str(), m.prioridad, m.etiquetas), ("ordenes · Te toca", "Necesita permiso para Bash", 4, "computer"));
        assert_eq!(mensaje("web", &espera(Tipo::Permiso, "mcp__git__push")).cuerpo, "Necesita permiso para mcp__git__push");
    }

    #[test]
    fn pregunta_dice_solo_el_estado_con_prioridad_normal() {
        let m = mensaje("ordenes", &espera(Tipo::Pregunta, "AskUserQuestion"));
        assert_eq!((m.cuerpo.as_str(), m.prioridad), ("Te hizo una pregunta", 3));
    }

    #[test]
    fn un_permiso_sin_herramienta_o_con_una_rara_no_la_nombra() {
        for rara in ["", "rm -rf /", "Bash\r\nX-Evil: 1", "ñandú", &"x".repeat(65)] {
            assert_eq!(mensaje("p", &espera(Tipo::Permiso, rara)).cuerpo, "Necesita permiso", "{rara:?}");
        }
        assert_eq!(mensaje("p", &espera(Tipo::Permiso, &"x".repeat(64))).cuerpo.len(), "Necesita permiso para ".len() + 64);
    }

    #[test]
    fn el_nombre_del_proyecto_se_limpia_y_se_acota() {
        assert_eq!(mensaje("  mi\r\nproy\t ", &espera(Tipo::Pregunta, "")).titulo, "mi  proy · Te toca");
        assert_eq!(mensaje("", &espera(Tipo::Pregunta, "")).titulo, "Claude Code · Te toca");
        assert_eq!(mensaje("   ", &espera(Tipo::Pregunta, "")).titulo, "Claude Code · Te toca");
        let largo = mensaje(&"a".repeat(100), &espera(Tipo::Pregunta, "")).titulo;
        assert_eq!(largo, format!("{}… · Te toca", "a".repeat(40)));
    }

    // --- encabezado ---

    #[test]
    fn base64_cumple_los_vectores_del_rfc_4648() {
        for (entrada, salida) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(entrada.as_bytes()), salida);
        }
    }

    #[test]
    fn el_encabezado_ascii_queda_igual() {
        assert_eq!(codificar_cabecera("hola mundo - 1"), "hola mundo - 1");
        assert_eq!(codificar_cabecera(""), "");
    }

    #[test]
    fn el_encabezado_con_enie_o_emoji_va_en_palabra_codificada() {
        assert_eq!(codificar_cabecera("año · Te toca"), "=?UTF-8?B?YcOxbyDCtyBUZSB0b2Nh?=");
        assert_eq!(codificar_cabecera("🚀 app · Te toca"), "=?UTF-8?B?8J+agCBhcHAgwrcgVGUgdG9jYQ==?=");
    }

    fn decodificar(b64: &str) -> Vec<u8> {
        let valor = |c: u8| b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|x| *x == c).unwrap() as u32;
        let mut salida = vec![];
        for trozo in b64.as_bytes().chunks(4) {
            let n = trozo.iter().filter(|c| **c != b'=').count();
            let bits = trozo.iter().filter(|c| **c != b'=').fold(0u32, |a, c| (a << 6) | valor(*c)) << (6 * (4 - n));
            salida.extend_from_slice(&bits.to_be_bytes()[1..n]);
        }
        salida
    }

    #[test]
    fn un_titulo_largo_se_parte_en_palabras_de_75_caracteres_que_vuelven_al_original() {
        let titulo = format!("{} · Te toca", "ñ🚀".repeat(20));
        let codificado = codificar_cabecera(&titulo);
        let palabras: Vec<&str> = codificado.split(' ').collect();
        assert!(palabras.len() > 1);
        let mut bytes = vec![];
        for p in &palabras {
            assert!(p.len() <= 75, "{p}");
            let medio = p.strip_prefix("=?UTF-8?B?").and_then(|r| r.strip_suffix("?=")).unwrap_or_else(|| panic!("{p}"));
            let trozo = decodificar(medio);
            assert!(String::from_utf8(trozo.clone()).is_ok(), "palabra con un carácter cortado: {p}");
            bytes.extend(trozo);
        }
        assert_eq!(String::from_utf8(bytes).unwrap(), titulo);
    }

    #[test]
    fn el_encabezado_nunca_lleva_saltos_de_linea() {
        let m = mensaje("a\r\nX-Evil: 1", &espera(Tipo::Pregunta, ""));
        let cabecera = codificar_cabecera(&m.titulo);
        assert!(!cabecera.contains(['\r', '\n']), "{cabecera:?}");
        assert!(!m.titulo.contains(['\r', '\n']));
    }

    // --- tópico y configuración ---

    #[test]
    fn el_ajuste_gana_al_archivo() {
        assert_eq!(resolver_topico(Some("de-ajustes"), Some("del-archivo")), Topico::Valido("de-ajustes".into()));
        assert_eq!(resolver_topico(None, Some("del-archivo")), Topico::Valido("del-archivo".into()));
    }

    #[test]
    fn del_archivo_se_toma_la_primera_linea_recortada_y_sin_bom() {
        assert_eq!(resolver_topico(None, Some("\u{feff}  mi_topico-1  \r\nresto\n")), Topico::Valido("mi_topico-1".into()));
        assert_eq!(resolver_topico(None, Some("abc\n")), Topico::Valido("abc".into()));
    }

    #[test]
    fn sin_ajuste_ni_archivo_o_vacios_no_hay_topico() {
        for archivo in [None, Some(""), Some("   "), Some("\n"), Some("\u{feff}"), Some("\n\nabc")] {
            assert_eq!(resolver_topico(None, archivo), Topico::Ninguno, "{archivo:?}");
        }
        assert_eq!(resolver_topico(Some("   "), None), Topico::Ninguno);
    }

    #[test]
    fn el_topico_valido_va_de_1_a_64_con_letras_numeros_guion_y_guion_bajo() {
        assert_eq!(resolver_topico(Some("a"), None), Topico::Valido("a".into()));
        assert_eq!(resolver_topico(Some(&"a".repeat(64)), None), Topico::Valido("a".repeat(64)));
        assert_eq!(resolver_topico(Some(&"a".repeat(65)), None), Topico::Invalido);
        for malo in ["con espacio", "con/barra", "ñandú", "a.b", "a?b", "a#b", "a%20b", "a\tb", "a,b"] {
            assert_eq!(resolver_topico(Some(malo), None), Topico::Invalido, "{malo}");
            assert_eq!(resolver_topico(None, Some(malo)), Topico::Invalido, "{malo}");
        }
    }

    #[test]
    fn un_ajuste_invalido_no_cae_al_archivo() {
        assert_eq!(resolver_topico(Some("mal topico"), Some("bueno")), Topico::Invalido);
    }

    #[test]
    fn configurar_arma_el_destino() {
        let p = Preferencias { ntfy_servidor: "http://127.0.0.1:8123".into(), ..Preferencias::default() };
        let Configuracion::Activa(d) = configurar(&Preferencias { ntfy_topico: Some("prueba".into()), ..p.clone() }, None) else { panic!("debía quedar activa") };
        assert_eq!((d.servidor.host.as_str(), d.servidor.puerto, d.topico.as_str()), ("127.0.0.1", 8123, "prueba"));
        let Configuracion::Activa(d) = configurar(&Preferencias::default(), Some("del-archivo\n")) else { panic!("debía quedar activa") };
        assert_eq!((d.servidor.host.as_str(), d.topico.as_str()), ("ntfy.sh", "del-archivo"));
    }

    #[test]
    fn sin_topico_queda_apagada_aunque_el_servidor_este_mal() {
        let p = Preferencias { ntfy_servidor: "no es una url".into(), ..Preferencias::default() };
        assert_eq!(configurar(&p, None), Configuracion::Apagada);
        assert_eq!(configurar(&p, Some("  ")), Configuracion::Apagada);
    }

    #[test]
    fn topico_o_servidor_invalidos_dan_configuracion_invalida_sin_decir_el_topico() {
        let con_topico = |servidor: &str| Preferencias { ntfy_topico: Some("secreto-privado".into()), ntfy_servidor: servidor.into(), ..Preferencias::default() };
        for c in [configurar(&con_topico("ftp://x"), None), configurar(&Preferencias { ntfy_topico: Some("sec reto".into()), ..Preferencias::default() }, None)] {
            let Configuracion::Invalida(motivo) = c else { panic!("debía ser inválida") };
            assert!(!motivo.contains("secreto") && !motivo.contains("sec reto"), "{motivo}");
            assert!(!motivo.is_empty());
        }
    }

    // --- inactividad y HTTP ---

    #[test]
    fn ms_inactivo_resta_con_vuelta() {
        assert_eq!(ms_inactivo(1_000, 400), 600);
        assert_eq!(ms_inactivo(5, 5), 0);
        assert_eq!(ms_inactivo(100, u32::MAX - 99), 200);
        assert_eq!(ms_inactivo(0, u32::MAX), 1);
        assert_eq!(ms_inactivo(0, 1), u64::from(u32::MAX));
    }

    #[test]
    fn solo_los_2xx_son_exito() {
        for ok in [200, 201, 204, 299] {
            assert!(http_ok(ok), "{ok}");
        }
        for mal in [0, 100, 199, 300, 302, 400, 403, 404, 429, 500, 503] {
            assert!(!http_ok(mal), "{mal}");
        }
    }

    fn aviso(estado: Estado, herramienta: &str) -> Aviso {
        Aviso {
            estado,
            proyecto: "p".into(),
            iniciales: "P".into(),
            hora: "10:00".into(),
            resumen: "texto del chat que no debe viajar".into(),
            sesion: "s".into(),
            cwd: "C:/p".into(),
            carpeta: "C:/p".into(),
            worktree: String::new(),
            abrir_chat: false,
            origen: crate::origen::Origen::Ninguno,
            duracion_segundos: None,
            resultado: None,
            archivos: None,
            pedido: None,
            desde_notificacion: false,
            herramienta: herramienta.into(),
        }
    }

    #[test]
    fn espera_de_traduce_el_aviso_y_el_termino_no_es_espera() {
        assert_eq!(espera_de(&aviso(Estado::Permiso, "Bash")), Some(espera(Tipo::Permiso, "Bash")));
        assert_eq!(espera_de(&aviso(Estado::Permiso, "")), Some(espera(Tipo::Permiso, "")));
        assert_eq!(espera_de(&aviso(Estado::Pregunta, "")), Some(espera(Tipo::Pregunta, "")));
        assert_eq!(espera_de(&aviso(Estado::Termino, "")), None);
    }

    #[test]
    fn las_herramientas_que_preguntan_cuentan_como_pregunta() {
        for h in ["AskUserQuestion", "ExitPlanMode"] {
            assert_eq!(espera_de(&aviso(Estado::Permiso, h)).map(|e| e.tipo), Some(Tipo::Pregunta), "{h}");
        }
    }

    #[test]
    fn la_espera_no_lleva_el_resumen_del_chat() {
        let e = espera_de(&aviso(Estado::Pregunta, "")).unwrap();
        assert!(!format!("{e:?}").contains("chat"));
    }
}
