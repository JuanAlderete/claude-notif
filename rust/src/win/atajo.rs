//! Registro del atajo global en la ventana del popup: WM_HOTKEY llega al mismo hilo que atiende los mensajes.

use crate::atajo;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};

pub const ID_ATAJO: i32 = 1;

/// Registra el atajo de los ajustes (o el de fábrica si no sirve). Si Windows lo rechaza (lo tiene otra app) queda en
/// `errores.log` y el popup sigue andando sin atajo. Devuelve si quedó registrado.
pub fn registrar(hwnd: HWND, texto: &str) -> bool {
    let (a, motivo) = atajo::resolver(texto);
    if let Some(m) = motivo {
        super::registrar_error("atajo", m);
    }
    let r = unsafe { RegisterHotKey(hwnd, ID_ATAJO, HOT_KEY_MODIFIERS(a.modificadores) | MOD_NOREPEAT, a.tecla) };
    if let Err(e) = &r {
        super::registrar_error("atajo", format!("no se pudo registrar {texto:?}: {e}"));
    }
    r.is_ok()
}

pub fn liberar(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, ID_ATAJO);
    }
}
