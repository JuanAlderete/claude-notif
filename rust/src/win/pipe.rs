//! Named pipe hook -> popup. El popup duerme bloqueado en ConnectNamedPipe: cero CPU mientras no llega nada.
//! El aviso cuenta como entregado solo cuando el popup confirma (1 byte): si se está cerrando, no confirma.

use std::sync::Arc;
use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::core::{PCWSTR, w};

const NOMBRE: PCWSTR = w!(r"\\.\pipe\claude-notif");
const CONFIRMADO: u8 = 1;

/// Manda un mensaje al popup y espera su confirmación. false si no hay popup o no lo aceptó.
pub fn enviar(datos: &[u8]) -> bool {
    unsafe {
        let abrir = || CreateFileW(NOMBRE, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None);
        let h = match abrir() {
            Ok(h) => h,
            // Todas las instancias ocupadas: esperar un poco a que se libere una.
            Err(_) if WaitNamedPipeW(NOMBRE, 300).as_bool() => match abrir() {
                Ok(h) => h,
                Err(_) => return false,
            },
            Err(_) => return false,
        };
        let mut n = 0u32;
        let escrito = WriteFile(h, Some(datos), Some(&mut n), None).is_ok() && n as usize == datos.len();
        let mut respuesta = [0u8; 1];
        let confirmado = escrito && ReadFile(h, Some(&mut respuesta), Some(&mut n), None).is_ok() && n == 1 && respuesta[0] == CONFIRMADO;
        let _ = CloseHandle(h);
        confirmado
    }
}

fn crear_instancia() -> HANDLE {
    unsafe {
        CreateNamedPipeW(
            NOMBRE,
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            512,
            64 * 1024,
            0,
            None,
        )
    }
}

fn leer_mensaje(h: HANDLE) -> Vec<u8> {
    let mut mensaje = Vec::new();
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let mut leidos = 0u32;
        let r = unsafe { ReadFile(h, Some(&mut buf), Some(&mut leidos), None) };
        mensaje.extend_from_slice(&buf[..leidos as usize]);
        match r {
            Ok(()) => return mensaje,
            Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() => continue,
            Err(_) => return Vec::new(),
        }
    }
}

/// Atiende el pipe. Cada conexión se lee en su propio hilo (un cliente lento no traba a los demás) y la próxima
/// instancia se crea antes de atender la actual (un hook que llega justo no encuentra el pipe cerrado).
/// `al_recibir` devuelve si aceptó el mensaje; solo entonces se confirma al hook.
pub fn escuchar(al_recibir: impl Fn(Vec<u8>) -> bool + Send + Sync + 'static) {
    let al_recibir = Arc::new(al_recibir);
    std::thread::spawn(move || {
        let mut h = crear_instancia();
        loop {
            if h.is_invalid() {
                std::thread::sleep(std::time::Duration::from_secs(1));
                h = crear_instancia();
                continue;
            }
            let conectado = unsafe { ConnectNamedPipe(h, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED };
            let actual = h.0 as isize;
            h = crear_instancia();
            let al_recibir = Arc::clone(&al_recibir);
            std::thread::spawn(move || unsafe {
                let h = HANDLE(actual as _);
                if conectado {
                    let mensaje = leer_mensaje(h);
                    if !mensaje.is_empty() && al_recibir(mensaje) {
                        let mut n = 0u32;
                        let _ = WriteFile(h, Some(&[CONFIRMADO]), Some(&mut n), None);
                        let _ = FlushFileBuffers(h); // que el hook lea la confirmación antes de desconectar
                    }
                }
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            });
        }
    });
}
