//! URI `claude-notif://abrir?cwd=..&sesion=..&chat=1&vscode=1` (o `&ventana=<hwnd>` si el chat es de una terminal): la arma el popup y la lee `abrir`.
//! Llega también desde el navegador (protocolo registrado), así que leerla valida todo.

use crate::origen::Origen;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destino {
    pub cwd: String,
    pub sesion: String,
    pub chat: bool,
    /// Dónde llevar al usuario. En una Ventana el título no viaja (no hace falta para enfocarla).
    pub origen: Origen,
}

const PREFIJO: &str = "claude-notif://abrir";

fn codificar(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decodificar(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

use crate::aviso::sesion_valida;

pub fn armar(cwd: &str, sesion: &str, chat: bool, origen: &Origen) -> String {
    let mut u = format!("{PREFIJO}?cwd={}&sesion={}", codificar(cwd), codificar(sesion));
    if chat {
        u.push_str("&chat=1");
    }
    match origen {
        Origen::Vscode => u.push_str("&vscode=1"),
        Origen::Ventana { hwnd, .. } => u.push_str(&format!("&ventana={hwnd}")),
        Origen::Delta { hilo } => u.push_str(&format!("&delta={}", codificar(hilo))),
        Origen::Ninguno => {}
    }
    u
}

/// Solo rutas locales absolutas con letra de unidad ("C:\..."). Rechaza UNC y rutas de red: tocarlas haría que
/// Windows se conecte a un servidor ajeno (y le mande el hash NTLM) desde un enlace de una página web.
pub fn ruta_local_valida(cwd: &str) -> bool {
    let b = cwd.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

pub fn leer(uri: &str) -> Option<Destino> {
    let resto = uri.strip_prefix(PREFIJO)?;
    let consulta = resto.strip_prefix("/?").or_else(|| resto.strip_prefix('?'))?;
    let (mut cwd, mut sesion, mut chat, mut origen) = (None, String::new(), false, Origen::Ninguno);
    for par in consulta.split('&') {
        let (k, v) = par.split_once('=').unwrap_or((par, ""));
        let v = decodificar(v)?;
        match k {
            "cwd" => cwd = Some(v),
            "sesion" => sesion = v,
            "chat" => chat = v == "1",
            "vscode" if v == "1" => origen = Origen::Vscode,
            "ventana" => {
                if let Some(hwnd) = v.parse::<i64>().ok().filter(|h| *h > 0) {
                    origen = Origen::Ventana { hwnd, titulo: String::new() };
                }
            }
            "delta" if crate::origen::hilo_valido(&v) => origen = Origen::Delta { hilo: v },
            _ => {}
        }
    }
    let cwd = cwd.filter(|c| ruta_local_valida(c) && !c.chars().any(|ch| ch.is_control() || ch == '"'))?;
    // El chat de la extensión solo se abre para un chat de VS Code con una sesión que se pueda poner en la URL.
    if !sesion_valida(&sesion) || origen != Origen::Vscode {
        chat = false;
    }
    if !sesion_valida(&sesion) {
        sesion.clear();
    }
    Some(Destino { cwd, sesion, chat, origen })
}

// Modos de falla:
// - Esquema o acción distintos -> None.
// - Sin cwd o cwd vacío -> None.
// - Codificación: espacios, acentos, &, = y % en la carpeta sobreviven ida y vuelta.
// - Porcentaje mal formado (%G1, % al final) -> None.
// - Sesión con caracteres raros -> se descarta (vacía) y chat queda en false.
// - Caracteres de control o comillas en cwd -> None (nunca llegan a la línea de comandos).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta_con_caracteres_dificiles() {
        for cwd in ["C:\\Users\\dev\\repo", "D:/año & más=100%/x", "C:\\a+b"] {
            let d = leer(&armar(cwd, "abc-123", true, &Origen::Vscode)).unwrap();
            assert_eq!(d, Destino { cwd: cwd.into(), sesion: "abc-123".into(), chat: true, origen: Origen::Vscode }, "{cwd}");
        }
    }

    #[test]
    fn sin_chat_ni_sesion() {
        assert_eq!(leer(&armar("C:/r", "", false, &Origen::Vscode)).unwrap(), Destino { cwd: "C:/r".into(), sesion: String::new(), chat: false, origen: Origen::Vscode });
    }

    #[test]
    fn rechaza_otro_esquema_otra_accion_y_sin_cwd() {
        assert_eq!(leer("http://abrir?cwd=C%3A"), None);
        assert_eq!(leer("claude-notif://borrar?cwd=C%3A"), None);
        assert_eq!(leer("claude-notif://abrir?sesion=x"), None);
        assert_eq!(leer("claude-notif://abrir?cwd="), None);
    }

    #[test]
    fn rechaza_porcentajes_rotos() {
        assert_eq!(leer("claude-notif://abrir?cwd=C%G1"), None);
        assert_eq!(leer("claude-notif://abrir?cwd=C%2"), None);
    }

    #[test]
    fn descarta_sesion_invalida_y_apaga_el_chat() {
        let d = leer("claude-notif://abrir?cwd=C%3A%2Fr&sesion=a%26b&chat=1&vscode=1").unwrap();
        assert_eq!((d.sesion.as_str(), d.chat), ("", false));
    }

    #[test]
    fn rechaza_comillas_y_control_en_la_carpeta() {
        assert_eq!(leer("claude-notif://abrir?cwd=C%3A%2F%22x"), None);
        assert_eq!(leer("claude-notif://abrir?cwd=C%3A%2F%0Ax"), None);
    }

    #[test]
    fn solo_acepta_rutas_locales_absolutas() {
        for cwd in [r"\\servidor\share", "//servidor/share", r"\\?\C:\x", r"\\.\pipe\x", "repo", r"..\x", "-x", "C:", "C:x", r"1:\x"] {
            assert_eq!(leer(&armar(cwd, "", false, &Origen::Vscode)), None, "{cwd}");
            assert!(!ruta_local_valida(cwd), "{cwd}");
        }
        for cwd in [r"C:\Users\dev\repo", "d:/proyectos/x", r"C:\"] {
            assert!(ruta_local_valida(cwd), "{cwd}");
        }
    }

    #[test]
    fn un_chat_de_terminal_lleva_su_ventana_y_nunca_abre_el_chat_de_vscode() {
        let o = Origen::Ventana { hwnd: 4_587_210, titulo: "⠂ x".into() };
        let d = leer(&armar("C:/r", "abc", true, &o)).unwrap();
        assert_eq!((d.origen, d.chat), (Origen::Ventana { hwnd: 4_587_210, titulo: String::new() }, false));
    }

    #[test]
    fn sin_origen_conocido_no_va_a_ningun_lado() {
        assert_eq!(leer(&armar("C:/r", "abc", false, &Origen::Ninguno)).unwrap().origen, Origen::Ninguno);
        assert_eq!(leer("claude-notif://abrir?cwd=C%3A%2Fr").unwrap().origen, Origen::Ninguno);
    }

    #[test]
    fn una_ventana_invalida_no_cuenta() {
        for v in ["0", "-5", "abc", "", "99999999999999999999"] {
            assert_eq!(leer(&format!("claude-notif://abrir?cwd=C%3A%2Fr&ventana={v}")).unwrap().origen, Origen::Ninguno, "{v}");
        }
    }

    #[test]
    fn tolera_la_barra_final_que_agrega_el_navegador() {
        assert_eq!(leer("claude-notif://abrir/?cwd=C%3A%2Fr").unwrap().cwd, "C:/r");
    }
    #[test]
    fn un_chat_de_delta_lleva_su_hilo_y_nunca_abre_el_chat_de_vscode() {
        let o = Origen::Delta { hilo: "abc-DEF_123".into() };
        let d = leer(&armar("C:/r", "abc", true, &o)).unwrap();
        assert_eq!((d.origen, d.chat), (Origen::Delta { hilo: "abc-DEF_123".into() }, false));
    }

    #[test]
    fn un_hilo_de_delta_invalido_no_cuenta() {
        for h in ["", "a%2Fb", "a%20b", "a%26b", "..%2F..", "a%22b", "a%0Ab", &"x".repeat(129)] {
            assert_eq!(leer(&format!("claude-notif://abrir?cwd=C%3A%2Fr&delta={h}")).unwrap().origen, Origen::Ninguno, "{h}");
        }
    }
}
