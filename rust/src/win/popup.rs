//! Popup: una ventana que no roba el foco, pegada abajo a la derecha. Todo es por eventos:
//! pipe (avisos), mouse, timers puntuales y SetWinEventHook (ventana al frente). Sin polling.

use super::dibujo::{self, ANCHO, CERRAR, Grafica, MARGEN};
use super::pipe::Recepcion;
use crate::animacion::{cubica_entrada, quintica_salida};
use crate::aviso::{Aviso, Estado};
use crate::arranque::{Arranque, arrancar};
use crate::botones::{self, Boton};
use crate::celular::{self, Destino, Push};
use crate::cola::{self, Clase, Cola, Entrada};
use crate::origen::Origen;
use crate::pendientes::{Estado as EstadoPedido, PENDIENTES, ahora_ms};
use crate::preferencias::{self, Preferencias};
use crate::permiso::{Decision, Mensaje, Pedido, leer_mensaje, notificacion_redundante};
use crate::{foco, pila, uri};
use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::DirectComposition::{IDCompositionVisual2, IDCompositionVisual3};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

const ANCHO_VENTANA: f32 = 392.0;
const TARJETA_X: f32 = 22.0;
const SEPARACION: f32 = 8.0;
const AIRE_ABAJO: f32 = 16.0;
const AIRE_ARRIBA: f32 = 16.0; // la ✕ sobresale 8 DIP y el hover sube 2
const ALTO_MAXIMO: f32 = 760.0;
const MAX_VISIBLES: usize = 4;
const SALIDA: f32 = 420.0;
const ENTRADA_MS: u64 = 520;

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_AVISO: u32 = WM_APP + 1;
const WM_FOCO: u32 = WM_APP + 2;
const WM_VENCIDO: u32 = WM_APP + 3;
const T_REGION: usize = 1;
const T_INACTIVO: usize = 2;
const T_CELULAR: usize = 3;
const T_AUTO: usize = 0x1_0000;
const T_QUITAR: usize = 0x2_0000;
const T_PEDIDO: usize = 0x3_0000;
/// Un pedido nacido con el popup espera este rato a que su hook se enganche; si no, la tarjeta sale.
const ENGANCHE_MS: u64 = 10_000;
const AUTO_CIERRE_MS: u32 = 8_000;
/// Cada cuánto se mira si alguna espera sin atender ya merece el aviso al celular (solo mientras haya esperas).
const CELULAR_MS: u32 = 30_000;
/// Cuántos destinos muertos se descartan por pulsación del atajo antes de rendirse hasta la próxima.
const INTENTOS_ATAJO: usize = 8;
// Sin tarjetas ni chats en la cola, el proceso se cierra: en reposo no existe (0 MB, 0 % CPU).
const INACTIVO_MS: u32 = 60 * 1000;

static VENTANA: AtomicIsize = AtomicIsize::new(0);
/// true desde que el popup decidió cerrarse: el pipe deja de aceptar (y de confirmar) avisos.
/// Se toma junto con el PostMessage del aviso, así ningún aviso confirmado queda en una ventana que se destruye.
static CERRANDO: Mutex<bool> = Mutex::new(false);

thread_local! {
    static POPUP: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zona {
    Cuerpo,
    Cerrar,
    Boton(Boton),
}

struct Tarjeta {
    id: u32,
    aviso: Aviso,
    espera: bool,
    alto: f32,
    top: f32,
    raiz: IDCompositionVisual2,
    contenido: IDCompositionVisual2,
    cerrar: IDCompositionVisual2,
    /// false: la acción no se ve entera, la tarjeta solo tiene Rechazar.
    permitir: bool,
    /// Cuándo terminó de aparecer (ms del reloj de pendientes): los botones se arman un rato después.
    aparecio_ms: u64,
    /// Realce de Permitir y Rechazar, ya ubicados sobre cada botón; solo en tarjetas con botones.
    realce_botones: Option<[IDCompositionVisual2; 2]>,
}

struct Popup {
    hwnd: HWND,
    g: Grafica,
    ancho_px: i32,
    alto_px: i32,
    alto: f32,
    tarjetas: Vec<Tarjeta>,
    saliendo: Vec<Tarjeta>,
    hover: Option<(u32, Zona)>,
    siguiendo_mouse: bool,
    siguiente_id: u32,
    ganchos: Vec<HWINEVENTHOOK>,
    visible: bool,
    /// Chats que esperan por vos (el atajo global te lleva al próximo). Mantiene vivo al popup.
    cola: Cola,
    /// Aviso al celular: a dónde mandarlo (None: apagado) y los umbrales de ausencia.
    celular: Option<Destino>,
    prefs: Preferencias,
    celular_activo: bool,
}

/// Avisos al celular que todavía están viajando: con alguno en vuelo el popup no se cierra (moriría a mitad del envío).
static ENVIOS_AL_CELULAR: AtomicUsize = AtomicUsize::new(0);

/// Un envío en vuelo: cuenta mientras viva, aunque el hilo termine mal o ni llegue a arrancar.
struct EnvioEnVuelo;

impl EnvioEnVuelo {
    fn nuevo() -> Self {
        ENVIOS_AL_CELULAR.fetch_add(1, Ordering::SeqCst);
        EnvioEnVuelo
    }
}

impl Drop for EnvioEnVuelo {
    fn drop(&mut self) {
        ENVIOS_AL_CELULAR.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Contesta un pedido de permiso. Solo cuenta la primera respuesta: lo que llegue después no cambia nada.
fn resolver(pedido: Option<Pedido>, decision: Decision) {
    if let Some(p) = pedido {
        PENDIENTES.resolver(p.id, decision);
    }
}

fn px(p: &Popup, v: f32) -> f32 {
    v * p.g.escala
}

impl Popup {
    fn fondo(&self) -> f32 {
        self.alto - AIRE_ABAJO
    }

    fn commit(&self) {
        unsafe {
            let _ = self.g.dcomp.Commit();
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(self.hwnd, id, ms, None);
        }
    }

    fn sin_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(self.hwnd, id);
        }
    }

    fn mover_x(&self, v: &IDCompositionVisual2, desde: f32, hasta: f32, ms: u32, curva: fn(f64) -> f64) {
        if let Ok(a) = self.g.animacion(px(self, desde), px(self, hasta), ms, curva) {
            unsafe {
                let _ = v.SetOffsetX(&a);
            }
        }
    }

    fn mover_y(&self, v: &IDCompositionVisual2, desde: f32, hasta: f32, ms: u32, curva: fn(f64) -> f64) {
        if let Ok(a) = self.g.animacion(px(self, desde), px(self, hasta), ms, curva) {
            unsafe {
                let _ = v.SetOffsetY(&a);
            }
        }
    }

    fn opacidad(&self, v: &IDCompositionVisual2, desde: f32, hasta: f32, ms: u32, curva: fn(f64) -> f64) {
        if let (Ok(v3), Ok(a)) = (v.cast::<IDCompositionVisual3>(), self.g.animacion(desde, hasta, ms, curva)) {
            unsafe {
                let _ = v3.SetOpacity(&a);
            }
        }
    }

    /// Muestra el aviso y deja el hook de foco como corresponde (la cola pudo cambiar aunque no haya tarjeta).
    fn mostrar(&mut self, aviso: Aviso, sonar: bool) {
        self.mostrar_aviso(aviso, sonar);
        self.sincronizar_foco();
    }

    fn mostrar_aviso(&mut self, aviso: Aviso, sonar: bool) {
        // El aviso del Notification de un permiso que la tarjeta de PermissionRequest ya cubre: ni tarjeta ni toast.
        let vivas: Vec<&Aviso> = self.tarjetas.iter().map(|t| &t.aviso).collect();
        if notificacion_redundante(&aviso, &vivas) {
            return;
        }
        // Las esperas anotadas que ya atendiste salen antes de decidir si esta se funde con alguna.
        self.quitar_vistos(false);
        let inactivo = super::presencia::inactivo_ms();
        if chat_al_frente(&aviso) {
            // Sin tarjeta: ya lo tenés delante. Una espera queda anotada solo si estás quieto y hay celular: si te alejás
            // sin tocar nada el chat sigue bloqueado y el celular tiene que enterarse. Activo, ya la estás viendo.
            if aviso.estado != Estado::Termino && cola::encolar_en_frente(inactivo, self.celular.is_some()) {
                self.cola.agregar_con_presencia(entrada_de(&aviso, ahora_ms()), inactivo);
                self.programar_celular();
            } else {
                self.cola.quitar(&clave_de(&aviso)); // ya lo estás viendo: no queda nada por ver
            }
            resolver(aviso.pedido, Decision::SinDecision); // sale el diálogo normal
            return;
        }
        // Lo que no viste queda en la cola aunque la tarjeta no aparezca (pantalla completa, No molestar).
        self.cola.agregar_con_presencia(entrada_de(&aviso, ahora_ms()), inactivo);
        self.programar_celular();
        // Sin interrupciones (pantalla completa, bloqueada, No molestar): solo la entrada del Centro, sin tarjeta ni sonido.
        // No se toca el timer de inactividad: si no hay nada más, el popup se cierra solo.
        if !crate::no_molestar::mostrar_tarjeta(super::no_molestar::estado_usuario(), super::no_molestar::perfil_no_molestar()) {
            // Una tarjeta vieja de la misma sesión quedaría con el estado anterior: sale como si la cerraras (reacomoda
            // la pila y oculta la ventana si queda vacía). Su toast lo reemplaza el nuevo, que usa la misma etiqueta.
            if !aviso.sesion.is_empty() {
                let viejas: Vec<u32> = self.tarjetas.iter().filter(|v| v.aviso.sesion == aviso.sesion).map(|v| v.id).collect();
                for id in viejas {
                    self.iniciar_salida(id, false);
                }
            }
            enviar_toast(&aviso);
            resolver(aviso.pedido, Decision::SinDecision); // nadie ve la tarjeta: no se espera
            return;
        }
        // Se dibuja antes de sacar la tarjeta vieja de la misma sesión: si el dibujo falla, la vieja queda.
        let pedido = aviso.pedido;
        let t = match self.g.dibujar(&aviso, super::enfasis()).and_then(|d| self.armar_visuales(aviso, d)) {
            Ok(t) => t,
            Err(e) => {
                super::registrar_error("dibujar tarjeta", e);
                resolver(pedido, Decision::SinDecision);
                return;
            }
        };
        if !t.aviso.sesion.is_empty() {
            let viejas: Vec<u32> = self.tarjetas.iter().filter(|v| v.aviso.sesion == t.aviso.sesion).map(|v| v.id).collect();
            for id in viejas {
                self.sacar(id);
            }
        }
        let (id, espera) = (t.id, t.espera);
        unsafe {
            let _ = self.g.raiz.AddVisual(&t.raiz, true, None);
        }
        self.tarjetas.insert(0, t);
        self.vigilar_pedido(id);
        while self.tarjetas.len() > MAX_VISIBLES {
            let i = self.tarjetas.iter().rposition(|t| !t.espera).unwrap_or(self.tarjetas.len() - 1);
            let id_sobra = self.tarjetas[i].id;
            self.sacar(id_sobra);
        }
        self.reubicar();
        // Entrada: desde afuera de la pantalla, con desaceleración larga.
        let nueva = &self.tarjetas[0];
        self.mover_x(&nueva.raiz, TARJETA_X + SALIDA, TARJETA_X, ENTRADA_MS as u32, quintica_salida);
        self.opacidad(&nueva.raiz, 0.0, 1.0, 260, quintica_salida);
        if !self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
            self.enganchar_foco();
        }
        self.commit();
        enviar_toast(&self.tarjetas[0].aviso);
        if espera {
            if sonar {
                let wav = super::ancho(&format!("{}\\Media\\Windows Notify Messaging.wav", std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())));
                unsafe {
                    let _ = PlaySoundW(PCWSTR(wav.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
                }
            }
        } else {
            self.timer(T_AUTO + id as usize, AUTO_CIERRE_MS);
        }
        self.sin_timer(T_INACTIVO);
    }

    fn armar_visuales(&mut self, aviso: Aviso, d: dibujo::Dibujo) -> windows::core::Result<Tarjeta> {
        let s = self.g.escala;
        unsafe {
            let raiz = self.g.dcomp.CreateVisual()?;
            let contenido = self.g.dcomp.CreateVisual()?;
            let cuerpo = self.g.dcomp.CreateVisual()?;
            cuerpo.SetContent(&d.cuerpo)?;
            cuerpo.SetOffsetX2(-MARGEN * s)?;
            cuerpo.SetOffsetY2(-MARGEN * s)?;
            contenido.AddVisual(&cuerpo, false, None)?;
            raiz.AddVisual(&contenido, false, None)?;
            raiz.SetOffsetX2(TARJETA_X * s)?;
            let cerrar = self.g.dcomp.CreateVisual()?;
            cerrar.SetContent(&d.cerrar)?;
            cerrar.SetOffsetX2(-8.0 * s)?;
            cerrar.SetOffsetY2(-8.0 * s)?;
            let mut realce_botones = None;
            if let Some(superficies) = &d.realce_botones {
                let y = botones::y_fila(d.alto);
                let armar = |i: usize| -> windows::core::Result<IDCompositionVisual2> {
                    let v = self.g.dcomp.CreateVisual()?;
                    v.SetContent(&superficies[i])?;
                    v.SetOffsetX2(Boton::AMBOS[i].x() * s)?;
                    v.SetOffsetY2(y * s)?;
                    Ok(v)
                };
                realce_botones = Some([armar(0)?, armar(1)?]);
            }
            self.siguiente_id = (self.siguiente_id + 1) & 0xFFFF;
            Ok(Tarjeta { id: self.siguiente_id, espera: aviso.estado != Estado::Termino, aviso, alto: d.alto, top: f32::NAN, raiz, contenido, cerrar, permitir: d.permitir, aparecio_ms: ahora_ms() + ENTRADA_MS, realce_botones })
        }
    }

    /// Lleva cada tarjeta a su lugar. Las que ya estaban se deslizan (FLIP): solo cambia el offset del visual.
    fn reubicar(&mut self) {
        let altos: Vec<f32> = self.tarjetas.iter().map(|t| t.alto).collect();
        let tops = pila::posiciones(&altos, self.fondo(), SEPARACION);
        let antes = self.tope_visible();
        for (i, nuevo) in tops.into_iter().enumerate() {
            let t = &self.tarjetas[i];
            if t.top.is_nan() {
                unsafe {
                    let _ = t.raiz.SetOffsetY2(px(self, nuevo));
                }
            } else if (t.top - nuevo).abs() > 0.1 {
                self.mover_y(&t.raiz, t.top, nuevo, 320, quintica_salida);
            }
            self.tarjetas[i].top = nuevo;
        }
        let despues = self.tope_visible();
        self.region(match (antes, despues) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        });
        self.timer(T_REGION, 650);
    }

    fn tope_visible(&self) -> Option<f32> {
        self.tarjetas.iter().chain(&self.saliendo).map(|t| t.top).filter(|t| !t.is_nan()).reduce(f32::min)
    }

    /// Solo la franja con tarjetas recibe el mouse; el resto de la ventana deja pasar los clics.
    fn region(&self, tope: Option<f32>) {
        let arriba = tope.map_or(self.alto_px, |t| (px(self, t - AIRE_ARRIBA).max(0.0)) as i32);
        unsafe {
            let rgn = CreateRectRgn(0, arriba, self.ancho_px, self.alto_px);
            SetWindowRgn(self.hwnd, rgn, true);
        }
    }

    /// Tras las animaciones: valores fijos en lugar de las animaciones terminadas (las libera) y región justa.
    fn asentar(&self) {
        unsafe {
            for t in &self.tarjetas {
                let _ = t.raiz.SetOffsetX2(px(self, TARJETA_X));
                let _ = t.raiz.SetOffsetY2(px(self, t.top));
                if let Ok(v3) = t.raiz.cast::<IDCompositionVisual3>() {
                    let _ = v3.SetOpacity2(1.0);
                }
            }
        }
        self.region(self.tope_visible());
        self.commit();
    }

    fn sacar(&mut self, id: u32) {
        if let Some(i) = self.tarjetas.iter().position(|t| t.id == id) {
            let t = self.tarjetas.remove(i);
            resolver(t.aviso.pedido, Decision::SinDecision);
            self.sin_timer(T_AUTO + id as usize);
            self.sin_timer(T_PEDIDO + id as usize);
            if self.hover.is_some_and(|(h, _)| h == id) {
                self.hover = None;
            }
            unsafe {
                let _ = self.g.raiz.RemoveVisual(&t.raiz);
            }
        }
    }

    fn iniciar_salida(&mut self, id: u32, borrar_toast: bool) {
        let Some(i) = self.tarjetas.iter().position(|t| t.id == id) else { return };
        let t = self.tarjetas.remove(i);
        resolver(t.aviso.pedido, Decision::SinDecision);
        self.sin_timer(T_AUTO + id as usize);
        self.sin_timer(T_PEDIDO + id as usize);
        if self.hover.is_some_and(|(h, _)| h == id) {
            self.hover = None;
        }
        if borrar_toast {
            super::toast::borrar(&t.aviso);
        }
        self.mover_x(&t.raiz, TARJETA_X, TARJETA_X + SALIDA, 260, cubica_entrada);
        self.opacidad(&t.raiz, 1.0, 0.0, 260, cubica_entrada);
        self.saliendo.push(t);
        self.timer(T_QUITAR + id as usize, 280);
        self.commit();
    }

    fn terminar_salida(&mut self, id: u32) {
        self.sin_timer(T_QUITAR + id as usize);
        if let Some(i) = self.saliendo.iter().position(|t| t.id == id) {
            let t = self.saliendo.remove(i);
            unsafe {
                let _ = self.g.raiz.RemoveVisual(&t.raiz);
            }
        }
        self.reubicar();
        self.commit();
        self.ocultar_si_vacio();
    }

    fn ocultar_si_vacio(&mut self) {
        if self.tarjetas.is_empty() && self.saliendo.is_empty() && self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
            self.sincronizar_foco();
            self.timer(T_INACTIVO, INACTIVO_MS);
        }
    }

    /// Cierre por inactividad, sin perder avisos: con el candado tomado, si ya hay un aviso en la cola se queda;
    /// si no, marca CERRANDO (el pipe deja de confirmar) y recién entonces destruye la ventana.
    fn cerrar_si_inactivo(&mut self) {
        self.quitar_vistos(false); // cubre un evento de foco que se haya perdido
        self.sincronizar_foco();
        if !self.cola.puede_cerrarse(ahora_ms(), self.tarjetas.len(), self.saliendo.len(), ENVIOS_AL_CELULAR.load(Ordering::SeqCst)) {
            return; // tarjetas a la vista, chats esperando o un aviso al celular en camino: no se cierra
        }
        let Ok(mut cerrando) = CERRANDO.lock() else { return };
        let mut msg = MSG::default();
        let hay_avisos = unsafe { PeekMessageW(&mut msg, self.hwnd, WM_AVISO, WM_AVISO, PM_NOREMOVE).as_bool() };
        if hay_avisos {
            return;
        }
        *cerrando = true;
        drop(cerrando);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn al_timer(&mut self, id: usize) {
        match id {
            T_REGION => {
                self.sin_timer(T_REGION);
                self.asentar();
            }
            T_INACTIVO => self.cerrar_si_inactivo(),
            T_CELULAR => self.revisar_celular(),
            i if (T_AUTO..T_QUITAR).contains(&i) => {
                let tarjeta = (i - T_AUTO) as u32;
                if self.hover.is_some_and(|(h, _)| h == tarjeta) {
                    self.timer(i, 2_000); // con el mouse encima no se va
                } else {
                    self.iniciar_salida(tarjeta, false);
                }
            }
            i if (T_QUITAR..T_PEDIDO).contains(&i) => self.terminar_salida((i - T_QUITAR) as u32),
            i if i >= T_PEDIDO => self.vigilar_pedido((i - T_PEDIDO) as u32),
            _ => {}
        }
    }

    fn zona_en(&self, x: f32, y: f32) -> Option<(u32, Zona)> {
        if let Some((h, _)) = self.hover {
            if let Some(t) = self.tarjetas.iter().find(|t| t.id == h) {
                let (cx, cy) = (TARJETA_X - 8.0 + CERRAR / 2.0, t.top - 2.0 - 8.0 + CERRAR / 2.0);
                if (x - cx).powi(2) + (y - cy).powi(2) <= (CERRAR / 2.0).powi(2) {
                    return Some((h, Zona::Cerrar));
                }
            }
        }
        let t = self.tarjetas.iter().find(|t| x >= TARJETA_X && x <= TARJETA_X + ANCHO && y >= t.top - 2.0 && y <= t.top + t.alto)?;
        let boton = t.realce_botones.as_ref().and_then(|_| botones::boton_en(x - TARJETA_X, y - t.top, t.alto, t.permitir));
        Some((t.id, boton.map_or(Zona::Cuerpo, Zona::Boton)))
    }

    fn poner_hover(&mut self, nuevo: Option<(u32, Zona)>) {
        let antes = self.hover;
        self.hover = nuevo;
        if antes == nuevo {
            return;
        }
        let busca = |id: u32| self.tarjetas.iter().find(|t| t.id == id);
        let (id_antes, id_despues) = (antes.map(|h| h.0), nuevo.map(|n| n.0));
        let realce = |h: Option<(u32, Zona)>| match h {
            Some((id, Zona::Boton(b))) => busca(id).and_then(|t| t.realce_botones.as_ref()).map(|r| &r[b as usize]),
            _ => None,
        };
        unsafe {
            if let (Some(v), Some(t)) = (realce(antes), id_antes.and_then(busca)) {
                let _ = t.contenido.RemoveVisual(v);
            }
            if id_antes != id_despues {
                if let Some(t) = id_antes.and_then(busca) {
                    let _ = t.contenido.RemoveVisual(&t.cerrar);
                    self.mover_y(&t.contenido, -2.0, 0.0, 150, quintica_salida);
                }
                if let Some(t) = id_despues.and_then(busca) {
                    // insertAbove=false sin referencia = encima de todos los hermanos (con true quedaría detrás).
                    let _ = t.contenido.AddVisual(&t.cerrar, false, None);
                    self.mover_y(&t.contenido, 0.0, -2.0, 150, quintica_salida);
                }
            }
            if let (Some(v), Some(t)) = (realce(nuevo), id_despues.and_then(busca)) {
                let _ = t.contenido.AddVisual(v, false, None);
            }
        }
        self.commit();
    }

    fn mover_mouse(&mut self, x: f32, y: f32) {
        if !self.siguiendo_mouse {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.siguiendo_mouse = true;
        }
        let z = self.zona_en(x, y);
        self.poner_hover(z);
    }

    fn clic(&mut self, x: f32, y: f32) {
        let Some((id, zona)) = self.zona_en(x, y) else { return };
        // Un clic que cae en un botón recién aparecido no decide nada: pudo ir dirigido a la ventana de atrás.
        if matches!(zona, Zona::Boton(_)) && self.tarjetas.iter().find(|t| t.id == id).is_some_and(|t| !botones::armado(ahora_ms(), t.aparecio_ms)) {
            return;
        }
        match (zona, self.tarjetas.iter().find(|t| t.id == id)) {
            // El botón contesta primero: al sacar la tarjeta, la salida ya no puede pisar la decisión.
            (Zona::Boton(b), Some(t)) => {
                resolver(t.aviso.pedido, b.decision());
                self.cola.quitar(&clave_de(&t.aviso)); // decidido: ya no espera por vos
            }
            (Zona::Cuerpo, Some(t)) => {
                self.cola.quitar(&clave_de(&t.aviso));
                ir_al_chat(destino_de(&t.aviso));
            }
            _ => {}
        }
        self.iniciar_salida(id, true);
        self.sincronizar_foco();
    }

    /// Arranca el reloj del aviso al celular si hace falta: solo existe mientras haya un destino y una espera sin empujar.
    fn programar_celular(&mut self) {
        if self.celular.is_some() && !self.celular_activo && self.cola.hay_esperas_sin_empujar() {
            self.celular_activo = true;
            self.timer(T_CELULAR, CELULAR_MS);
        }
    }

    /// Cada tic: las esperas que siguen sin atender y con vos ausente mandan su aviso (una vez), fuera de este hilo.
    fn revisar_celular(&mut self) {
        self.quitar_vistos(false);
        self.cola.purgar(ahora_ms());
        if let Some(destino) = self.celular.clone().filter(|_| self.cola.hay_esperas_sin_empujar()) {
            let (ahora, presencia, prefs) = (ahora_ms(), super::presencia::leer(), &self.prefs);
            let listas = self.cola.esperas_a_empujar(&|e| e.espera.as_ref().is_some_and(|x| celular::debe_empujar(e.desde_ms, x, ahora, presencia, prefs)));
            for e in listas {
                if let Some(espera) = &e.espera {
                    let (destino, mensaje, en_vuelo) = (destino.clone(), celular::mensaje(&e.proyecto, espera), EnvioEnVuelo::nuevo());
                    std::thread::spawn(move || {
                        let _en_vuelo = en_vuelo; // al terminar (o si el hilo ni arrancó) deja de contar
                        enviar_celular(&destino, &mensaje);
                    });
                }
            }
        }
        // Sin nada más que empujar el reloj sobra; vuelve cuando entre una espera nueva.
        if self.celular.is_none() || !self.cola.hay_esperas_sin_empujar() {
            self.celular_activo = false;
            self.sin_timer(T_CELULAR);
        }
    }

    /// El atajo: lleva al próximo chat de la cola. Si su ventana ya no existe se descarta y se prueba el siguiente.
    fn ir_al_siguiente(&mut self) {
        self.quitar_vistos(true); // los que ya tenés al frente no cuentan: el atajo no te lleva a donde ya estás
        let Some(e) = self.cola.tomar(ahora_ms(), &super::abrir::destino_vivo, INTENTOS_ATAJO) else {
            self.sincronizar_foco();
            return;
        };
        let tarjetas: Vec<u32> = self.tarjetas.iter().filter(|t| clave_de(&t.aviso) == e.clave).map(|t| t.id).collect();
        for id in tarjetas {
            self.iniciar_salida(id, true);
        }
        ir_al_chat(e.destino);
        self.sincronizar_foco();
    }

    /// Los chats de la cola que ya atendiste dejan de esperar, tengan tarjeta o no: los que tenés al frente y donde tocaste
    /// algo desde que empezó la espera (un chat que quedó al frente mientras te ibas sigue esperando). Con `explicito`
    /// (el atajo, una acción tuya) basta con que estén al frente.
    fn quitar_vistos(&mut self, explicito: bool) {
        let (ahora, inactivo) = (ahora_ms(), super::presencia::inactivo_ms());
        self.cola.quitar_vistos(&|e| {
            let al_frente = chat_al_frente_de(&e.destino.origen, &e.proyecto, &e.worktree);
            if explicito { al_frente } else { cola::atendida(al_frente, inactivo, e.desde_ms, ahora) }
        });
    }

    fn revisar_foco(&mut self) {
        self.quitar_vistos(false);
        let ids: Vec<u32> = self.tarjetas.iter().filter(|t| chat_al_frente(&t.aviso)).map(|t| t.id).collect();
        for id in ids {
            self.iniciar_salida(id, true);
        }
        self.sincronizar_foco();
    }

    /// Pone un temporizador al vencimiento del pedido de la tarjeta, sin depender de ningún hilo del pipe. Al sonar, si el
    /// pedido venció (o ya no está pendiente) la tarjeta sale; si cambió su plazo (se enganchó el hook) se reprograma.
    fn vigilar_pedido(&mut self, tarjeta: u32) {
        let Some(pedido) = self.tarjetas.iter().find(|t| t.id == tarjeta).and_then(|t| t.aviso.pedido).filter(|p| p.botones) else {
            self.sin_timer(T_PEDIDO + tarjeta as usize);
            return;
        };
        match PENDIENTES.vigilar(pedido.id) {
            EstadoPedido::Pendiente(vence) => {
                let falta = vence.saturating_sub(ahora_ms()).clamp(1, u64::from(u32::MAX));
                self.timer(T_PEDIDO + tarjeta as usize, falta as u32);
            }
            _ => self.iniciar_salida(tarjeta, false),
        }
    }

    /// El hook dejó de esperar: la tarjeta ya no puede contestar nada, así que sale (el toast queda en el Centro).
    fn pedido_vencido(&mut self, pedido: u64) {
        let ids: Vec<u32> = self.tarjetas.iter().filter(|t| t.aviso.pedido.is_some_and(|p| p.id == pedido)).map(|t| t.id).collect();
        for id in ids {
            self.iniciar_salida(id, false);
        }
    }

    /// El hook de foco vive mientras haya una tarjeta a la vista o un chat en la cola.
    fn sincronizar_foco(&mut self) {
        if cola::debe_enganchar_foco(self.visible, self.cola.vacia()) {
            self.enganchar_foco();
        } else {
            self.desenganchar_foco();
        }
    }

    fn enganchar_foco(&mut self) {
        if !self.ganchos.is_empty() {
            return;
        }
        unsafe {
            for ev in [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_NAMECHANGE] {
                let h = SetWinEventHook(ev, ev, None, Some(evento_foco), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                if !h.is_invalid() {
                    self.ganchos.push(h);
                }
            }
        }
    }

    fn desenganchar_foco(&mut self) {
        for h in self.ganchos.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Entrada del Centro de notificaciones (con o sin tarjeta).
fn enviar_toast(a: &Aviso) {
    super::toast::enviar(a, &uri::armar(&a.cwd, &a.sesion, a.abrir_chat, &a.origen));
}

/// ¿Ya estás mirando ese chat? VS Code: la ventana del proyecto al frente. Terminal: esa ventana con la pestaña
/// del chat activa (con otra pestaña delante, el aviso igual aparece).
fn chat_al_frente(aviso: &Aviso) -> bool {
    chat_al_frente_de(&aviso.origen, &aviso.proyecto, &aviso.worktree)
}

fn chat_al_frente_de(origen: &Origen, proyecto: &str, worktree: &str) -> bool {
    match origen {
        Origen::Vscode => vscode_del_proyecto_al_frente(proyecto) || (!worktree.is_empty() && vscode_del_proyecto_al_frente(worktree)),
        Origen::Ventana { hwnd, titulo } => super::ventana::esta_al_frente(*hwnd, titulo),
        // Delta no dice qué hilo tiene a la vista: ante la duda se avisa (un aviso de más, nunca uno perdido).
        Origen::Delta { .. } | Origen::Ninguno => false,
    }
}

fn clave_de(a: &Aviso) -> String {
    cola::clave(&a.sesion, &a.cwd)
}

fn destino_de(a: &Aviso) -> uri::Destino {
    uri::Destino { cwd: a.cwd.clone(), sesion: a.sesion.clone(), chat: a.abrir_chat, origen: a.origen.clone() }
}

fn entrada_de(a: &Aviso, ahora_ms: u64) -> Entrada {
    let clase = if a.estado == Estado::Termino { Clase::Termino } else { Clase::Espera };
    Entrada { clave: clave_de(a), clase, desde_ms: ahora_ms, destino: destino_de(a), proyecto: a.proyecto.clone(), worktree: a.worktree.clone(), espera: crate::celular::espera_de(a) }
}

/// Destino del aviso al celular según los ajustes y `~/.claude/ntfy-topico.txt`. Sin tópico queda apagado en silencio;
/// un tópico o servidor inválido deja una línea en errores.log (sin el tópico) y lo apaga.
fn configurar_celular(prefs: &Preferencias) -> Option<Destino> {
    let archivo = if prefs.ntfy_topico.is_none() {
        std::env::var_os("USERPROFILE").and_then(|u| std::fs::read_to_string(std::path::Path::new(&u).join(".claude").join("ntfy-topico.txt")).ok())
    } else {
        None
    };
    match celular::configurar(prefs, archivo.as_deref()) {
        celular::Configuracion::Activa(d) => Some(d),
        celular::Configuracion::Apagada => None,
        celular::Configuracion::Invalida(motivo) => {
            super::registrar_error("celular", motivo);
            None
        }
    }
}

/// Manda el aviso (en su hilo). Un fallo o un HTTP que no sea 2xx deja una línea en errores.log; no se reintenta.
fn enviar_celular(destino: &Destino, mensaje: &Push) {
    match super::red::publicar(destino, mensaje) {
        Ok(codigo) if celular::http_ok(codigo) => {}
        Ok(codigo) => super::registrar_error("celular", format!("el servidor respondió HTTP {codigo}")),
        Err(e) => super::registrar_error("celular", e),
    }
}

/// Lleva a la persona al chat, fuera del hilo de mensajes (abrir puede esperar a VS Code).
fn ir_al_chat(d: uri::Destino) {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    std::thread::spawn(move || super::abrir::abrir(&d));
}

fn vscode_del_proyecto_al_frente(proyecto: &str) -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return false;
        }
        let mut titulo = [0u16; 512];
        let n = GetWindowTextW(h, &mut titulo);
        let titulo = String::from_utf16_lossy(&titulo[..n.max(0) as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(proc_) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut ruta = [0u16; 1024];
        let mut largo = ruta.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_, PROCESS_NAME_WIN32, windows::core::PWSTR(ruta.as_mut_ptr()), &mut largo).is_ok();
        let _ = CloseHandle(proc_);
        if !ok {
            return false;
        }
        let ruta = String::from_utf16_lossy(&ruta[..largo as usize]);
        let exe = ruta.rsplit('\\').next().unwrap_or("");
        foco::es_ventana_del_proyecto(exe, &titulo, proyecto)
    }
}

unsafe extern "system" fn evento_foco(_: HWINEVENTHOOK, ev: u32, hwnd: HWND, objeto: i32, _: i32, _: u32, _: u32) {
    unsafe {
        if ev == EVENT_OBJECT_NAMECHANGE && (objeto != OBJID_WINDOW.0 || hwnd != GetForegroundWindow()) {
            return;
        }
        let _ = PostMessageW(HWND(VENTANA.load(Ordering::Relaxed) as _), WM_FOCO, WPARAM(0), LPARAM(0));
    }
}

/// Corre `f` con el popup. false si no pudo (en uso o ya no existe): `f` no corrió.
fn con_popup(f: impl FnOnce(&mut Popup)) -> bool {
    POPUP.with(|c| match c.try_borrow_mut() {
        Ok(mut b) => b.as_mut().map(f).is_some(),
        Err(_) => false,
    })
}

/// Muestra el aviso. Si el popup no pudo recibirlo, no hay tarjeta que conteste: su pedido queda sin decisión y el hook no espera.
fn mostrar_o_soltar(aviso: Aviso) {
    let pedido = aviso.pedido;
    if !con_popup(|p| p.mostrar(aviso, true)) {
        resolver(pedido, Decision::SinDecision);
    }
}

fn coords(p: &Popup, lp: LPARAM) -> (f32, f32) {
    let x = (lp.0 & 0xFFFF) as i16 as f32;
    let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
    (x / p.g.escala, y / p.g.escala)
}

unsafe extern "system" fn proc_ventana(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_AVISO => {
                mostrar_o_soltar(*Box::from_raw(lp.0 as *mut Aviso));
                return LRESULT(0);
            }
            WM_FOCO => {
                con_popup(|p| p.revisar_foco());
                return LRESULT(0);
            }
            WM_HOTKEY if wp.0 as i32 == super::atajo::ID_ATAJO => {
                con_popup(|p| p.ir_al_siguiente());
                return LRESULT(0);
            }
            WM_VENCIDO => {
                con_popup(|p| p.pedido_vencido(wp.0 as u64));
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                con_popup(|p| {
                    let (x, y) = coords(p, lp);
                    p.mover_mouse(x, y);
                });
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                con_popup(|p| {
                    p.siguiendo_mouse = false;
                    p.poner_hover(None);
                });
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                con_popup(|p| {
                    let (x, y) = coords(p, lp);
                    p.clic(x, y);
                });
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                let mut sobre = false;
                con_popup(|p| sobre = p.hover.is_some());
                SetCursor(LoadCursorW(None, if sobre { IDC_HAND } else { IDC_ARROW }).unwrap_or_default());
                return LRESULT(1);
            }
            WM_TIMER => {
                con_popup(|p| p.al_timer(wp.0));
                return LRESULT(0);
            }
            WM_DESTROY => {
                super::atajo::liberar(hwnd);
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

/// Toma el mutex de instancia única. Lo devuelve si este proceso queda como el popup.
fn tomar_mutex() -> Option<HANDLE> {
    unsafe {
        let h = CreateMutexW(None, true, w!(r"Local\ClaudeNotifPopup")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            None
        } else {
            Some(h)
        }
    }
}

pub fn correr(inicial: Option<Aviso>) {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Instancia única. Si ya hay otro popup, se le pasa el aviso; si ese se está cerrando, se espera y se toma su lugar.
    let mutex = Cell::new(None);
    let datos = inicial.as_ref().and_then(|a| serde_json::to_vec(a).ok());
    let arranque = arrancar(
        &|| {
            mutex.set(tomar_mutex());
            mutex.get().is_some()
        },
        &|| datos.as_ref().is_some_and(|d| super::pipe::enviar(d)),
        &|ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
    );
    match arranque {
        Arranque::SerPopup => {}
        Arranque::Reenviado => return,
        Arranque::Fallo => {
            if inicial.is_some() {
                super::registrar_error("popup", "no se pudo entregar el aviso ni tomar el control");
            }
            return;
        }
    }
    if let Err(e) = iniciar_y_atender(inicial) {
        super::registrar_error("arranque del popup", e);
    }
}

fn iniciar_y_atender(inicial: Option<Aviso>) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let instancia = GetModuleHandleW(None)?;
        let clase = WNDCLASSW { lpfnWndProc: Some(proc_ventana), hInstance: instancia.into(), lpszClassName: w!("ClaudeNotifPopup"), ..Default::default() };
        RegisterClassW(&clase);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("ClaudeNotifPopup"),
            w!("Claude Code"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            instancia,
            None,
        )?;
        VENTANA.store(hwnd.0 as isize, Ordering::Relaxed);

        let escala = GetDpiForWindow(hwnd) as f32 / 96.0;
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&mut area as *mut RECT).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let ancho_px = (ANCHO_VENTANA * escala).ceil() as i32;
        let alto_px = ((ALTO_MAXIMO * escala) as i32).min(area.bottom - area.top);
        let margen = (4.0 * escala) as i32;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, area.right - ancho_px - margen, area.bottom - alto_px - margen, ancho_px, alto_px, SWP_NOACTIVATE);

        let prefs = preferencias::cargar(&|| std::fs::read_to_string(super::ruta_preferencias()?).ok());
        let g = Grafica::nueva(hwnd, escala)?;
        let celular = configurar_celular(&prefs);
        let popup = Popup {
            hwnd,
            g,
            ancho_px,
            alto_px,
            alto: alto_px as f32 / escala,
            tarjetas: vec![],
            saliendo: vec![],
            hover: None,
            siguiendo_mouse: false,
            siguiente_id: 0,
            ganchos: vec![],
            visible: false,
            cola: Cola::nueva(prefs.cola_termino_minutos * 60_000).con_push(celular.is_some()),
            celular,
            prefs: prefs.clone(),
            celular_activo: false,
        };
        popup.region(None);
        POPUP.with(|c| *c.borrow_mut() = Some(popup));

        // Se anota antes de abrir el pipe: ningún enganche puede llegar a un pedido que todavía no existe.
        if let Some(p) = inicial.as_ref().and_then(|a| a.pedido.filter(|p| p.botones).map(|p| (p, a.sesion.as_str()))) {
            PENDIENTES.registrar_inicial(p.0.id, p.1, p.0.plazo_ms(), ENGANCHE_MS);
        }
        let destino = hwnd.0 as isize;
        super::pipe::escuchar(
            move |datos| {
                let Some(mensaje) = leer_mensaje(&datos) else { return Recepcion::Rechazada };
                let Ok(cerrando) = CERRANDO.lock() else { return Recepcion::Rechazada };
                if *cerrando {
                    return Recepcion::Rechazada;
                }
                let aviso = match mensaje {
                    Mensaje::Espera(id) => return Recepcion::AceptadaYEsperar(id),
                    Mensaje::Aviso(aviso) => aviso,
                };
                // Se anota antes de encolar: la tarjeta no puede resolver un pedido que todavía no existe.
                let pedido = aviso.pedido.filter(|p| p.botones);
                if let Some(p) = pedido {
                    PENDIENTES.registrar(p.id, &aviso.sesion, p.plazo_ms());
                }
                let caja = Box::into_raw(aviso);
                if PostMessageW(HWND(destino as _), WM_AVISO, WPARAM(0), LPARAM(caja as isize)).is_ok() {
                    return pedido.map_or(Recepcion::Aceptada, |p| Recepcion::AceptadaYEsperar(p.id));
                }
                drop(Box::from_raw(caja));
                resolver(pedido, Decision::SinDecision);
                super::registrar_error("pipe", "no se pudo encolar el aviso en la ventana");
                Recepcion::Rechazada
            },
            move |pedido| {
                let _ = PostMessageW(HWND(destino as _), WM_VENCIDO, WPARAM(pedido as usize), LPARAM(0));
            },
        );
        SetTimer(hwnd, T_INACTIVO, INACTIVO_MS, None);
        super::atajo::registrar(hwnd, &prefs.atajo);
        if let Some(aviso) = inicial {
            mostrar_o_soltar(aviso);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Cierre: ningún hook se queda esperando una tarjeta que ya no existe.
        PENDIENTES.resolver_todo(Decision::SinDecision);
        Ok(())
    }
}
