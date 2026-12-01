//! Copia del aviso en el Centro de notificaciones, sin banner (el banner es el popup).

use crate::aviso::Aviso;
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;

const AUMID: &str = "Claude.Notificaciones";
const GRUPO: &str = "claude";

fn escapar(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn etiqueta(aviso: &Aviso) -> String {
    if aviso.sesion.is_empty() { "sin-sesion".into() } else { aviso.sesion.chars().take(64).collect() }
}

pub fn enviar(aviso: &Aviso, uri: &str) {
    let r = (|| -> windows::core::Result<()> {
        let xml = format!(
            r#"<toast activationType="protocol" launch="{}"><visual><binding template="ToastGeneric"><text>{}{} · {}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
            escapar(uri),
            aviso.marca_texto(),
            escapar(&aviso.proyecto),
            escapar(&aviso.texto_estado()),
            escapar(&aviso.resumen)
        );
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetTag(&HSTRING::from(etiqueta(aviso)))?;
        toast.SetGroup(&HSTRING::from(GRUPO))?;
        toast.SetSuppressPopup(true)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)
    })();
    if let Err(e) = r {
        super::registrar_error("toast", e);
    }
}

pub fn borrar(aviso: &Aviso) {
    let _ = (|| -> windows::core::Result<()> {
        ToastNotificationManager::History()?.RemoveGroupedTagWithId(&HSTRING::from(etiqueta(aviso)), &HSTRING::from(GRUPO), &HSTRING::from(AUMID))
    })();
}
