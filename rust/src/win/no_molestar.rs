//! Lecturas del sistema para decidir si se muestra la tarjeta. Todo es "mejor esfuerzo": ante cualquier falla, None.

use crate::no_molestar::{EstadoUsuario, PerfilNoMolestar, estado_desde_codigo, perfil_desde_valor};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Shell::SHQueryUserNotificationState;
use windows::core::{s, w};

/// Estado documentado de `SHQueryUserNotificationState`.
pub fn estado_usuario() -> Option<EstadoUsuario> {
    let estado = unsafe { SHQueryUserNotificationState() }.ok()?;
    estado_desde_codigo(estado.0)
}

/// WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED. Nombre no documentado, tomado de notas de la comunidad (sin fuente oficial).
const WNF_QUIETHOURS_PERFIL: u64 = 0x0D83_063E_A3BF_1C75;

type NtQueryWnfStateData = unsafe extern "system" fn(
    state_name: *const u64,
    type_id: *const core::ffi::c_void,
    explicit_scope: *const core::ffi::c_void,
    change_stamp: *mut u32,
    buffer: *mut core::ffi::c_void,
    buffer_size: *mut u32,
) -> i32;

/// Perfil de "No molestar" leído del estado WNF no documentado. None si la API no existe o falla.
pub fn perfil_no_molestar() -> Option<PerfilNoMolestar> {
    // ntdll siempre está cargada: se toma su handle sin sumar referencias.
    let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) }.ok()?;
    let consulta = unsafe { GetProcAddress(ntdll, s!("NtQueryWnfStateData")) }?;
    // SAFETY: la firma coincide con la de ntdll; si el export cambiara, el resultado se descarta por el estado devuelto.
    let consulta: NtQueryWnfStateData = unsafe { core::mem::transmute(consulta) };
    let nombre = WNF_QUIETHOURS_PERFIL;
    let mut sello = 0u32;
    let mut dato = [0u8; 4];
    let mut largo = dato.len() as u32;
    let estado = unsafe { consulta(&nombre, core::ptr::null(), core::ptr::null(), &mut sello, dato.as_mut_ptr().cast(), &mut largo) };
    if estado < 0 || largo != 4 {
        return None;
    }
    perfil_desde_valor(u32::from_le_bytes(dato))
}

#[cfg(test)]
mod tests {
    /// Chequeo manual sobre la PC real: `cargo test lectura_real -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn lectura_real() {
        println!("estado_usuario = {:?}", super::estado_usuario());
        println!("perfil_no_molestar = {:?}", super::perfil_no_molestar());
    }
}
