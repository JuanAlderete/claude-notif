//! El atajo global como lo escribe la persona ("Ctrl+Alt+C") convertido en modificadores y tecla virtual de Windows.

pub const POR_DEFECTO: &str = "Ctrl+Alt+C";

/// Banderas de `RegisterHotKey` (MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN).
const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atajo {
    /// Combinación de MOD_*.
    pub modificadores: u32,
    /// Código de tecla virtual (VK_*).
    pub tecla: u32,
}

/// `POR_DEFECTO` ya parseado (un test lo mantiene al día).
const FABRICA: Atajo = Atajo { modificadores: MOD_CONTROL | MOD_ALT, tecla: 0x43 };

/// "Ctrl+Alt+C" -> Atajo. Sin mayúsculas obligatorias ni espacios obligatorios. None si no se entiende.
pub fn parsear(texto: &str) -> Option<Atajo> {
    let mut modificadores = 0;
    let mut tecla = None;
    for parte in texto.split('+').map(str::trim) {
        let bandera = match parte.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => Some(MOD_CONTROL),
            "alt" => Some(MOD_ALT),
            "shift" => Some(MOD_SHIFT),
            "win" => Some(MOD_WIN),
            _ => None,
        };
        match bandera {
            Some(b) if modificadores & b == 0 => modificadores |= b,
            Some(_) => return None,
            None if tecla.is_none() => tecla = Some(tecla_virtual(parte)?),
            None => return None,
        }
    }
    (modificadores != 0).then_some(Atajo { modificadores, tecla: tecla? })
}

/// A-Z, 0-9 y F1-F24 (sin ceros a la izquierda).
fn tecla_virtual(parte: &str) -> Option<u32> {
    let mayus = parte.to_ascii_uppercase();
    let b = mayus.as_bytes();
    match b {
        [c @ (b'A'..=b'Z' | b'0'..=b'9')] => Some(u32::from(*c)),
        [b'F', resto @ ..] if matches!(resto.first(), Some(b'1'..=b'9')) && resto.iter().all(u8::is_ascii_digit) => {
            let n: u32 = mayus[1..].parse().ok()?;
            (1..=24).contains(&n).then_some(0x70 + n - 1)
        }
        _ => None,
    }
}

/// El atajo de los ajustes, o el de fábrica si no sirve. El texto devuelto (si hay) es el motivo para el log.
pub fn resolver(texto: &str) -> (Atajo, Option<String>) {
    match parsear(texto) {
        Some(a) => (a, None),
        None => (
            FABRICA,
            Some(format!("atajo {texto:?} inválido, se usa {POR_DEFECTO}")),
        ),
    }
}

// Modos de falla:
// - Texto vacío, partes vacías ("Ctrl++C", "Ctrl+Alt+"), sin tecla, sin modificador (una letra sola secuestraría el teclado) -> None.
// - Dos teclas ("Ctrl+A+B"), modificador repetido ("Ctrl+Ctrl+C"), tecla desconocida ("Ctrl+Ñ", "Ctrl+Enter") -> None.
// - F0, F25, ceros a la izquierda ("F01") -> None. Mayúsculas, minúsculas y espacios alrededor del "+" valen.
// - Inválido en los ajustes -> el atajo de fábrica y un texto para el log.
#[cfg(test)]
mod tests {
    use super::*;

    const CTRL_ALT: u32 = MOD_CONTROL | MOD_ALT;

    #[test]
    fn entiende_el_atajo_de_fabrica() {
        assert_eq!(parsear("Ctrl+Alt+C"), Some(Atajo { modificadores: CTRL_ALT, tecla: 0x43 }));
    }

    #[test]
    fn mayusculas_minusculas_y_espacios_dan_lo_mismo() {
        let esperado = parsear("Ctrl+Alt+C");
        for t in ["ctrl+alt+c", "CTRL+ALT+C", "  Ctrl + Alt + c ", "alt+ctrl+C", "Control+Alt+C"] {
            assert_eq!(parsear(t), esperado, "{t:?}");
        }
    }

    #[test]
    fn todos_los_modificadores() {
        assert_eq!(parsear("Shift+Win+Ctrl+Alt+Z"), Some(Atajo { modificadores: 0xF, tecla: 0x5A }));
        assert_eq!(parsear("Win+Q").map(|a| a.modificadores), Some(MOD_WIN));
        assert_eq!(parsear("Shift+Q").map(|a| a.modificadores), Some(MOD_SHIFT));
    }

    #[test]
    fn letras_digitos_y_funciones() {
        assert_eq!(parsear("Ctrl+A").map(|a| a.tecla), Some(0x41));
        assert_eq!(parsear("Ctrl+Z").map(|a| a.tecla), Some(0x5A));
        assert_eq!(parsear("Ctrl+0").map(|a| a.tecla), Some(0x30));
        assert_eq!(parsear("Ctrl+9").map(|a| a.tecla), Some(0x39));
        assert_eq!(parsear("Ctrl+F1").map(|a| a.tecla), Some(0x70));
        assert_eq!(parsear("Ctrl+f12").map(|a| a.tecla), Some(0x7B));
        assert_eq!(parsear("Alt+F24").map(|a| a.tecla), Some(0x87));
    }

    #[test]
    fn rechaza_lo_que_no_se_entiende() {
        for t in [
            "", "   ", "+", "C", "Ctrl", "Ctrl+Alt", "Ctrl++C", "Ctrl+Alt+", "+Ctrl+C", "Ctrl+A+B", "Ctrl+Ctrl+C", "Ctrl+Control+C", "Ctrl+Ñ",
            "Ctrl+Enter", "Ctrl+F0", "Ctrl+F25", "Ctrl+F01", "Ctrl+10", "Ctrl+-", "F5", "Ctrl+Alt+C+",
        ] {
            assert_eq!(parsear(t), None, "{t:?}");
        }
    }

    #[test]
    fn resolver_usa_el_atajo_valido() {
        let (a, motivo) = resolver("Ctrl+Shift+N");
        assert_eq!((a, motivo), (Atajo { modificadores: MOD_CONTROL | MOD_SHIFT, tecla: 0x4E }, None));
    }

    #[test]
    fn resolver_cae_al_de_fabrica_y_explica() {
        let fabrica = parsear(POR_DEFECTO).unwrap();
        for t in ["", "basura", "Ctrl+Alt", "F5"] {
            let (a, motivo) = resolver(t);
            assert_eq!(a, fabrica, "{t:?}");
            assert!(motivo.is_some_and(|m| m.contains(&format!("{t:?}")) && m.contains(POR_DEFECTO)), "{t:?}");
        }
    }

    #[test]
    fn el_atajo_de_fabrica_siempre_es_valido() {
        assert!(parsear(POR_DEFECTO).is_some());
    }
}
