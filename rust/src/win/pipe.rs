//! Named pipe hook -> popup. El popup duerme bloqueado en ConnectNamedPipe: cero CPU mientras no llega nada.
//! El aviso cuenta como entregado solo cuando el popup confirma (1 byte): si se está cerrando, no confirma.

use crate::pendientes::{Esperado, PENDIENTES};
use crate::permiso::{self, Decision};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE, PeekNamedPipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
};
use windows::core::{PCWSTR, w};

const NOMBRE: PCWSTR = w!(r"\\.\pipe\claude-notif");
const CONFIRMADO: u8 = 1;
/// Cuánto espera el hook la confirmación de un popup que recibió el mensaje: un popup colgado no cuelga al hook.
const CONFIRMACION_MAX: Duration = Duration::from_secs(5);
/// Cada cuánto el hilo que espera una decisión mira si el hook sigue del otro lado.
const REBANADA: Duration = Duration::from_secs(1);

/// Abre el pipe del popup (esperando un poco si todas las instancias están ocupadas).
fn conectar() -> Option<HANDLE> {
    unsafe {
        let abrir = || CreateFileW(NOMBRE, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None);
        match abrir() {
            Ok(h) => Some(h),
            Err(_) if WaitNamedPipeW(NOMBRE, 300).as_bool() => abrir().ok(),
            Err(_) => None,
        }
    }
}

/// Qué pasó al entregarle un mensaje al popup.
enum Entrega {
    Confirmada,
    Rechazada,
    /// No confirmó a tiempo. El handle no se cierra: un hilo sigue leyendo y cerrarlo trabaría al hook (el proceso sale enseguida).
    Colgada,
}

/// Escribe el mensaje y espera, como mucho `limite`, la confirmación del popup.
fn entregar(h: HANDLE, datos: &[u8], limite: Duration) -> Entrega {
    let escrito = unsafe {
        let mut n = 0u32;
        WriteFile(h, Some(datos), Some(&mut n), None).is_ok() && n as usize == datos.len()
    };
    if !escrito {
        return Entrega::Rechazada;
    }
    let crudo = h.0 as isize;
    match permiso::con_limite(limite, move || leer_byte(HANDLE(crudo as _))) {
        Some(Some(CONFIRMADO)) => Entrega::Confirmada,
        Some(_) => Entrega::Rechazada,
        None => Entrega::Colgada,
    }
}

fn cerrar(h: HANDLE) {
    unsafe {
        let _ = CloseHandle(h);
    }
}

fn leer_byte(h: HANDLE) -> Option<u8> {
    let (mut b, mut n) = ([0u8; 1], 0u32);
    (unsafe { ReadFile(h, Some(&mut b), Some(&mut n), None) }.is_ok() && n == 1).then_some(b[0])
}

/// Manda un mensaje al popup y espera su confirmación. false si no hay popup o no lo aceptó.
pub fn enviar(datos: &[u8]) -> bool {
    let Some(h) = conectar() else { return false };
    match entregar(h, datos, CONFIRMACION_MAX) {
        Entrega::Confirmada => {
            cerrar(h);
            true
        }
        Entrega::Rechazada => {
            cerrar(h);
            false
        }
        Entrega::Colgada => false,
    }
}

/// Manda un mensaje que pide una decisión y espera como mucho `restante_ms` (confirmación incluida) el byte con la respuesta.
/// None: el popup no lo aceptó (no hay popup, se está cerrando). Some(SinDecision): lo aceptó pero no hubo respuesta
/// a tiempo, el popup se cerró o la respuesta no se entiende. Sin decisión, Claude Code muestra su diálogo normal.
pub fn pedir(datos: &[u8], restante_ms: u64) -> Option<Decision> {
    let inicio = Instant::now();
    let limite = Duration::from_millis(restante_ms);
    let h = conectar()?;
    match entregar(h, datos, CONFIRMACION_MAX.min(limite)) {
        Entrega::Confirmada => {}
        Entrega::Rechazada => {
            cerrar(h);
            return None;
        }
        Entrega::Colgada => return Some(Decision::SinDecision),
    }
    let crudo = h.0 as isize;
    // Con tiempo vencido el handle no se cierra: el hilo sigue leyendo y el proceso termina enseguida.
    let leido = permiso::con_limite(limite.saturating_sub(inicio.elapsed()), move || leer_byte(HANDLE(crudo as _))).flatten();
    if leido.is_some() {
        cerrar(h);
    }
    Some(leido.map_or(Decision::SinDecision, Decision::desde_byte))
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

/// Qué hizo el popup con un mensaje.
pub enum Recepcion {
    Rechazada,
    /// Aceptado: se confirma al hook y se cierra la conexión.
    Aceptada,
    /// Aceptado: se confirma y la conexión queda abierta hasta que ese pedido tenga decisión.
    AceptadaYEsperar(u64),
}

/// ¿El hook del otro lado ya no está (murió o cerró el pipe)? PeekNamedPipe falla con pipe roto.
fn cliente_se_fue(h: HANDLE) -> bool {
    unsafe { PeekNamedPipe(h, None, 0, None, None, None).is_err() }
}

/// Espera la decisión de un pedido en rebanadas: entre una y otra mira si el hook sigue ahí. Si se fue, o el pedido
/// venció, resuelve sin decisión y llama a `al_vencer` (la tarjeta ya no tiene a quién contestar).
fn esperar_decision(h: HANDLE, id: u64, al_vencer: &dyn Fn(u64)) -> Decision {
    loop {
        match PENDIENTES.esperar_rebanada(id, REBANADA) {
            Some(Esperado::Decision(d)) => return d,
            Some(Esperado::Vencido) => {
                al_vencer(id);
                return Decision::SinDecision;
            }
            Some(Esperado::Desconocido) => return Decision::SinDecision,
            None if cliente_se_fue(h) => {
                PENDIENTES.resolver(id, Decision::SinDecision);
                al_vencer(id);
                return Decision::SinDecision;
            }
            None => {}
        }
    }
}

/// Atiende el pipe. Cada conexión se lee en su propio hilo (un cliente lento no traba a los demás) y la próxima
/// instancia se crea antes de atender la actual (un hook que llega justo no encuentra el pipe cerrado).
/// `al_recibir` decide qué hacer con el mensaje; solo si lo acepta se confirma al hook. Si pidió esperar un pedido, el
/// hilo de esa conexión duerme (en rebanadas de 1 s, mirando si el hook sigue ahí) hasta que la tarjeta lo resuelva y
/// escribe un byte con la decisión. Si el pedido vence o el hook se va, contesta sin decisión y llama a `al_vencer`
/// (para que la interfaz saque la tarjeta, que ya no puede responder).
pub fn escuchar(al_recibir: impl Fn(Vec<u8>) -> Recepcion + Send + Sync + 'static, al_vencer: impl Fn(u64) + Send + Sync + 'static) {
    let al_recibir = Arc::new(al_recibir);
    let al_vencer = Arc::new(al_vencer);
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
            let al_vencer = Arc::clone(&al_vencer);
            std::thread::spawn(move || unsafe {
                let h = HANDLE(actual as _);
                if conectado {
                    let mensaje = leer_mensaje(h);
                    let recepcion = if mensaje.is_empty() { Recepcion::Rechazada } else { al_recibir(mensaje) };
                    if !matches!(recepcion, Recepcion::Rechazada) {
                        let mut n = 0u32;
                        let _ = WriteFile(h, Some(&[CONFIRMADO]), Some(&mut n), None);
                        if let Recepcion::AceptadaYEsperar(id) = recepcion {
                            let decision = esperar_decision(h, id, &*al_vencer);
                            let _ = WriteFile(h, Some(&[decision.a_byte()]), Some(&mut n), None);
                        }
                        let _ = FlushFileBuffers(h); // que el hook lea la confirmación antes de desconectar
                    }
                }
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            });
        }
    });
}
