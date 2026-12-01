//! POST del aviso al celular con WinHTTP. Bloquea: se llama desde un hilo aparte, nunca desde el de la ventana.

use crate::celular::{Destino, Push, codificar_cabecera};
use core::ffi::c_void;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

/// Tope de cada etapa (resolver, conectar, enviar, recibir). Peor caso: unos 20 s, siempre en su hilo.
const TIEMPO_MS: i32 = 5_000;

/// Manejador de WinHTTP que se cierra solo.
struct Manejador(*mut c_void);

impl Manejador {
    fn nuevo(h: *mut c_void, paso: &str) -> Result<Self, String> {
        if h.is_null() { Err(format!("{paso}: {}", windows::core::Error::from_win32())) } else { Ok(Manejador(h)) }
    }
}

impl Drop for Manejador {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn paso<T>(r: windows::core::Result<T>, nombre: &str) -> Result<T, String> {
    r.map_err(|e| format!("{nombre}: {e}"))
}

/// Manda el mensaje y devuelve el código HTTP. El texto del error nunca incluye el tópico ni el cuerpo.
pub fn publicar(destino: &Destino, m: &Push) -> Result<u32, String> {
    let host = super::ancho(&destino.servidor.host);
    let ruta = super::ancho(&destino.servidor.ruta(&destino.topico));
    let cabeceras: Vec<u16> = format!(
        "Title: {}\r\nPriority: {}\r\nTags: {}\r\nContent-Type: text/plain; charset=utf-8",
        codificar_cabecera(&m.titulo),
        m.prioridad,
        m.etiquetas
    )
    .encode_utf16()
    .collect();
    let cuerpo = m.cuerpo.as_bytes();
    let largo = u32::try_from(cuerpo.len()).map_err(|_| "cuerpo demasiado grande".to_string())?;
    unsafe {
        let sesion = Manejador::nuevo(WinHttpOpen(w!("claude-notif"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0), "abrir sesión")?;
        paso(WinHttpSetTimeouts(sesion.0, TIEMPO_MS, TIEMPO_MS, TIEMPO_MS, TIEMPO_MS), "plazos")?;
        let conexion = Manejador::nuevo(WinHttpConnect(sesion.0, PCWSTR(host.as_ptr()), destino.servidor.puerto, 0), "conectar")?;
        let banderas = WINHTTP_OPEN_REQUEST_FLAGS(if destino.servidor.seguro { WINHTTP_FLAG_SECURE.0 } else { 0 });
        let pedido = Manejador::nuevo(
            WinHttpOpenRequest(conexion.0, w!("POST"), PCWSTR(ruta.as_ptr()), PCWSTR::null(), PCWSTR::null(), core::ptr::null(), banderas),
            "armar el pedido",
        )?;
        paso(WinHttpSendRequest(pedido.0, Some(&cabeceras), Some(cuerpo.as_ptr().cast()), largo, largo, 0), "enviar")?;
        paso(WinHttpReceiveResponse(pedido.0, core::ptr::null_mut()), "esperar la respuesta")?;
        let mut codigo = 0u32;
        let mut tamano = size_of::<u32>() as u32;
        paso(
            WinHttpQueryHeaders(pedido.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some((&mut codigo as *mut u32).cast()), &mut tamano, core::ptr::null_mut()),
            "leer el código",
        )?;
        Ok(codigo)
    }
}

// Modos de falla (todo contra un servidor local en 127.0.0.1, nunca internet):
// - 2xx / 4xx / 429 -> Ok(código); lo que decide si es éxito es `celular::http_ok`.
// - Puerto sin nadie escuchando, o servidor que cuelga la conexión -> Err sin el tópico ni el cuerpo.
// - Título con ñ o emoji -> viaja codificado en ASCII.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::celular::{Espera, Tipo, mensaje};
    use crate::servidor::Servidor;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Un servidor de un solo uso: lee el pedido entero, contesta `estado` y devuelve lo que recibió.
    fn servidor_local(estado: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        let oyente = TcpListener::bind("127.0.0.1:0").unwrap();
        let puerto = oyente.local_addr().unwrap().port();
        let hilo = std::thread::spawn(move || {
            let (mut c, _) = oyente.accept().unwrap();
            let mut recibido = Vec::new();
            let mut buf = [0u8; 2048];
            loop {
                let n = c.read(&mut buf).unwrap();
                recibido.extend_from_slice(&buf[..n]);
                let texto = String::from_utf8_lossy(&recibido).to_string();
                if let Some((cab, cuerpo)) = texto.split_once("\r\n\r\n") {
                    let largo = cab.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if cuerpo.len() >= largo {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let _ = c.write_all(format!("HTTP/1.1 {estado}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
            String::from_utf8_lossy(&recibido).to_string()
        });
        (puerto, hilo)
    }

    fn destino(puerto: u16) -> Destino {
        Destino { servidor: Servidor { seguro: false, host: "127.0.0.1".into(), puerto, prefijo: "/pre".into() }, topico: "tema-falso".into() }
    }

    fn push() -> Push {
        mensaje("año 🚀", &Espera { tipo: Tipo::Permiso, herramienta: "Bash".into(), empujada: false })
    }

    #[test]
    fn manda_un_post_con_titulo_prioridad_etiquetas_y_cuerpo() {
        let (puerto, hilo) = servidor_local("200 OK");
        assert_eq!(publicar(&destino(puerto), &push()), Ok(200));
        let pedido = hilo.join().unwrap();
        let minusculas = pedido.to_ascii_lowercase();
        assert!(pedido.starts_with("POST /pre/tema-falso HTTP/1.1\r\n"), "{pedido}");
        assert!(minusculas.contains("\r\npriority: 4\r\n") && minusculas.contains("\r\ntags: computer\r\n"), "{pedido}");
        assert!(pedido.contains("\r\nTitle: =?UTF-8?B?"), "{pedido}");
        assert!(pedido.is_ascii(), "los encabezados salen en ASCII: {pedido}");
        assert!(pedido.ends_with("\r\n\r\nNecesita permiso para Bash"), "{pedido}");
    }

    #[test]
    fn un_429_o_un_500_llegan_como_codigo_y_no_como_exito() {
        for (estado, codigo) in [("429 Too Many Requests", 429), ("500 Internal Server Error", 500)] {
            let (puerto, hilo) = servidor_local(estado);
            assert_eq!(publicar(&destino(puerto), &push()), Ok(codigo));
            hilo.join().unwrap();
            assert!(!crate::celular::http_ok(codigo));
        }
    }

    #[test]
    fn sin_nadie_escuchando_da_error_sin_el_topico() {
        let libre = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port(); // se cierra al salir de la línea
        let e = publicar(&destino(libre), &push()).unwrap_err();
        assert!(!e.is_empty() && !e.contains("tema-falso"), "{e}");
    }
}
