//! Dirección del servidor ntfy (`ntfy_servidor`): se parte en partes para WinHTTP. Pura, sin red.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Servidor {
    pub seguro: bool,
    pub host: String,
    pub puerto: u16,
    /// Ruta previa al tópico, sin barra final ("" o "/ntfy").
    pub prefijo: String,
}
impl Servidor {
    /// Ruta del POST: prefijo + "/" + tópico.
    pub fn ruta(&self, topico: &str) -> String {
        format!("{}/{topico}", self.prefijo)
    }
}

fn host_valido(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with(['-', '.'])
        && !host.contains("..")
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn prefijo_valido(ruta: &str) -> bool {
    ruta.chars().all(|c| c.is_ascii_alphanumeric() || "/-._~".contains(c))
}

/// None si no es una URL http(s) simple (sin usuario, consulta, fragmento ni IPv6).
pub fn parsear(url: &str) -> Option<Servidor> {
    let url = url.trim();
    let (esquema, resto) = url.split_once("://")?;
    let seguro = match esquema.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (autoridad, ruta) = match resto.find('/') {
        Some(i) => resto.split_at(i),
        None => (resto, ""),
    };
    let (host, puerto) = match autoridad.split_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p != 0)?),
        None => (autoridad, if seguro { 443 } else { 80 }),
    };
    let prefijo = ruta.trim_end_matches('/');
    (host_valido(host) && prefijo_valido(prefijo)).then(|| Servidor { seguro, host: host.to_string(), puerto, prefijo: prefijo.to_string() })
}


// Modos de falla:
// - Vacía, sin esquema, esquema distinto de http/https, sin host -> None.
// - Puerto 0, mayor a 65535, no numérico o vacío -> None; 1 y 65535 valen.
// - Usuario@, consulta, fragmento, espacios, caracteres de control, no ASCII, IPv6 entre corchetes -> None.
// - Con barra final o sin ella da lo mismo; el esquema no distingue mayúsculas; los bordes se recortan.
#[cfg(test)]
mod tests {
    use super::*;

    fn s(seguro: bool, host: &str, puerto: u16, prefijo: &str) -> Servidor {
        Servidor { seguro, host: host.into(), puerto, prefijo: prefijo.into() }
    }

    #[test]
    fn https_usa_443_y_http_usa_80_por_defecto() {
        assert_eq!(parsear("https://ntfy.sh"), Some(s(true, "ntfy.sh", 443, "")));
        assert_eq!(parsear("http://ntfy.local"), Some(s(false, "ntfy.local", 80, "")));
    }

    #[test]
    fn lee_puerto_y_prefijo() {
        assert_eq!(parsear("http://127.0.0.1:8123"), Some(s(false, "127.0.0.1", 8123, "")));
        assert_eq!(parsear("https://mi.host:8443/ntfy/"), Some(s(true, "mi.host", 8443, "/ntfy")));
        assert_eq!(parsear("https://mi.host/a/b"), Some(s(true, "mi.host", 443, "/a/b")));
    }

    #[test]
    fn barra_final_esquema_en_mayusculas_y_bordes_dan_lo_mismo() {
        assert_eq!(parsear("  HTTPS://ntfy.sh/  "), parsear("https://ntfy.sh"));
        assert_eq!(parsear("https://ntfy.sh///"), parsear("https://ntfy.sh"));
    }

    #[test]
    fn la_ruta_une_prefijo_y_topico() {
        assert_eq!(parsear("https://ntfy.sh").unwrap().ruta("abc-1"), "/abc-1");
        assert_eq!(parsear("https://h/ntfy").unwrap().ruta("abc"), "/ntfy/abc");
    }

    #[test]
    fn puertos_en_el_borde() {
        assert_eq!(parsear("http://h:1").map(|x| x.puerto), Some(1));
        assert_eq!(parsear("http://h:65535").map(|x| x.puerto), Some(65535));
        for malo in ["http://h:0", "http://h:65536", "http://h:abc", "http://h:", "http://h:-1", "http://h:80:80"] {
            assert_eq!(parsear(malo), None, "{malo}");
        }
    }

    #[test]
    fn lo_que_no_es_una_url_http_simple_se_rechaza() {
        for malo in [
            "", "   ", "ntfy.sh", "ftp://h", "file:///c", "https://", "https:///x", "//h", "https:/h",
            "https://u:p@h", "https://u@h", "https://h?x=1", "https://h/a?x=1", "https://h#f", "https://h h", "https://h/a b",
            "https://[::1]", "https://[::1]:80", "https://hôst", "https://h\u{7}", "https://h/\u{7}", "https://-h", "https://h..x",
        ] {
            assert_eq!(parsear(malo), None, "{malo:?}");
        }
    }
}
