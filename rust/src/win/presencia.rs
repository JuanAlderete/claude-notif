//! Si estás frente a la PC: tiempo sin tocar teclado ni mouse y pantalla bloqueada. Mejor esfuerzo: lo que no se sabe es None.

use crate::celular::{Presencia, ms_inactivo};
use crate::no_molestar::pantalla_bloqueada;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

/// Cuánto hace que no tocás teclado ni mouse; None si no se pudo medir.
pub fn inactivo_ms() -> Option<u64> {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut info) }.as_bool().then(|| ms_inactivo(unsafe { GetTickCount() }, info.dwTime))
}

pub fn leer() -> Presencia {
    Presencia { inactivo_ms: inactivo_ms(), bloqueada: pantalla_bloqueada(super::no_molestar::estado_usuario()) }
}

#[cfg(test)]
mod tests {
    /// Chequeo manual sobre la PC real: `cargo test presencia_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn presencia_real() {
        println!("presencia = {:?}", super::leer());
    }
}
