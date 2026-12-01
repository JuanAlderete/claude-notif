//! Pedidos de permiso en vuelo: cada uno se resuelve UNA sola vez (la primera decisión gana). Las tarjetas y el
//! pipe hablan a través de este registro: la interfaz resuelve, el hilo de cada conexión espera.

use crate::permiso::Decision;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Cuánto se conserva una decisión ya resuelta, para que un hook que se engancha tarde la encuentre.
const RETENCION_MS: u64 = 60_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Estado {
    /// Sin decidir; vence en `vence_ms`.
    Pendiente(u64),
    Resuelto(Decision),
    /// Sin decidir y ya pasó su plazo.
    Vencido,
    Desconocido,
}

struct Entrada {
    id: u64,
    sesion: String,
    vence_ms: u64,
    /// Hasta cuándo puede seguir sin que un hook se enganche; None: ya hay hook (o nunca hizo falta).
    enganche_hasta_ms: Option<u64>,
    decision: Option<Decision>,
}

#[derive(Default)]
pub struct Registro {
    entradas: Vec<Entrada>,
}

impl Registro {
    pub const fn nuevo() -> Self {
        Registro { entradas: Vec::new() }
    }

    /// Anota un pedido pendiente. Un id repetido reemplaza al anterior.
    pub fn registrar(&mut self, id: u64, sesion: &str, ahora_ms: u64, espera_ms: u64) {
        self.purgar(ahora_ms);
        self.entradas.retain(|e| e.id != id);
        self.entradas.push(Entrada { id, sesion: sesion.to_string(), vence_ms: ahora_ms.saturating_add(espera_ms), enganche_hasta_ms: None, decision: None });
    }

    /// Como `registrar`, pero si ningún hook se engancha antes de `ventana_ms` el pedido vence (la tarjeta no tiene a quién contestar).
    pub fn registrar_sin_enganche(&mut self, id: u64, sesion: &str, ahora_ms: u64, espera_ms: u64, ventana_ms: u64) {
        self.registrar(id, sesion, ahora_ms, espera_ms);
        if let Some(e) = self.entradas.iter_mut().find(|e| e.id == id) {
            e.enganche_hasta_ms = Some(ahora_ms.saturating_add(ventana_ms));
        }
    }

    /// Un hook se enganchó al pedido: ya no corre la ventana de enganche. false si no estaba pendiente.
    pub fn enganchar(&mut self, id: u64) -> bool {
        match self.entradas.iter_mut().find(|e| e.id == id && e.decision.is_none()) {
            Some(e) => {
                e.enganche_hasta_ms = None;
                true
            }
            None => false,
        }
    }

    /// Resuelve si seguía pendiente. true solo para la primera decisión.
    pub fn resolver(&mut self, id: u64, d: Decision) -> bool {
        match self.entradas.iter_mut().find(|e| e.id == id && e.decision.is_none()) {
            Some(e) => {
                e.decision = Some(d);
                true
            }
            None => false,
        }
    }

    /// Resuelve todos los pendientes de una sesión salvo `salvo`. Devuelve los ids resueltos.
    pub fn resolver_sesion(&mut self, sesion: &str, salvo: u64, d: Decision) -> Vec<u64> {
        self.resolver_donde(d, |e| e.sesion == sesion && e.id != salvo)
    }

    /// Resuelve todos los pendientes (cierre del popup). Devuelve los ids resueltos.
    pub fn resolver_todo(&mut self, d: Decision) -> Vec<u64> {
        self.resolver_donde(d, |_| true)
    }

    fn resolver_donde(&mut self, d: Decision, filtro: impl Fn(&Entrada) -> bool) -> Vec<u64> {
        let mut resueltos = vec![];
        for e in self.entradas.iter_mut().filter(|e| e.decision.is_none() && filtro(e)) {
            e.decision = Some(d);
            resueltos.push(e.id);
        }
        resueltos
    }

    pub fn consultar(&self, id: u64, ahora_ms: u64) -> Estado {
        match self.entradas.iter().find(|e| e.id == id) {
            None => Estado::Desconocido,
            Some(Entrada { decision: Some(d), .. }) => Estado::Resuelto(*d),
            Some(e) => {
                let vence = e.enganche_hasta_ms.map_or(e.vence_ms, |h| h.min(e.vence_ms));
                if ahora_ms >= vence { Estado::Vencido } else { Estado::Pendiente(vence) }
            }
        }
    }

    /// Descarta lo resuelto hace más de la retención.
    fn purgar(&mut self, ahora_ms: u64) {
        self.entradas.retain(|e| e.vence_ms.saturating_add(RETENCION_MS) > ahora_ms);
    }

    #[cfg(test)]
    pub fn cantidad(&self) -> usize {
        self.entradas.len()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Esperado {
    Decision(Decision),
    /// Este hilo fue el que vio vencer el pedido (y lo resolvió sin decisión): le toca avisar a la interfaz.
    Vencido,
    Desconocido,
}

/// El registro compartido entre hilos, con el aviso para despertar a quien espera.
pub struct Pendientes {
    registro: Mutex<Registro>,
    cambio: Condvar,
}

pub fn ahora_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).ok().and_then(|d| u64::try_from(d.as_millis()).ok()).unwrap_or(0)
}

impl Pendientes {
    pub const fn nuevo() -> Self {
        Pendientes { registro: Mutex::new(Registro::nuevo()), cambio: Condvar::new() }
    }

    fn registro(&self) -> MutexGuard<'_, Registro> {
        self.registro.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Anota un pedido nuevo. Los pedidos viejos de la misma sesión quedan sin decisión: Claude ya pasó a otra cosa.
    pub fn registrar(&self, id: u64, sesion: &str, espera_ms: u64) {
        {
            let mut r = self.registro();
            if !sesion.is_empty() {
                r.resolver_sesion(sesion, id, Decision::SinDecision);
            }
            r.registrar(id, sesion, ahora_ms(), espera_ms);
        }
        self.cambio.notify_all();
    }

    pub fn resolver(&self, id: u64, d: Decision) -> bool {
        let resuelto = self.registro().resolver(id, d);
        self.cambio.notify_all();
        resuelto
    }

    pub fn resolver_todo(&self, d: Decision) -> usize {
        let n = self.registro().resolver_todo(d).len();
        self.cambio.notify_all();
        n
    }

    /// Como `registrar`, para una tarjeta que nació con el popup: el hook se engancha después, y si no lo hace en `enganche_ms` vence.
    pub fn registrar_inicial(&self, id: u64, sesion: &str, espera_ms: u64, enganche_ms: u64) {
        {
            let mut r = self.registro();
            if !sesion.is_empty() {
                r.resolver_sesion(sesion, id, Decision::SinDecision);
            }
            r.registrar_sin_enganche(id, sesion, ahora_ms(), espera_ms, enganche_ms);
        }
        self.cambio.notify_all();
    }

    /// Lo que ve la interfaz: el estado del pedido. Si ya venció, queda resuelto sin decisión.
    pub fn vigilar(&self, id: u64) -> Estado {
        let mut registro = self.registro();
        let estado = registro.consultar(id, ahora_ms());
        if estado == Estado::Vencido {
            registro.resolver(id, Decision::SinDecision);
            drop(registro);
            self.cambio.notify_all();
        }
        estado
    }

    /// Espera hasta `rebanada`: Some si el pedido se resolvió, venció o no existe; None si sigue pendiente. Engancha el pedido.
    pub fn esperar_rebanada(&self, id: u64, rebanada: Duration) -> Option<Esperado> {
        let limite = ahora_ms().saturating_add(u64::try_from(rebanada.as_millis()).unwrap_or(u64::MAX));
        let mut registro = self.registro();
        registro.enganchar(id);
        loop {
            let ahora = ahora_ms();
            match registro.consultar(id, ahora) {
                Estado::Resuelto(d) => return Some(Esperado::Decision(d)),
                Estado::Desconocido => return Some(Esperado::Desconocido),
                Estado::Vencido => {
                    registro.resolver(id, Decision::SinDecision);
                    self.cambio.notify_all();
                    return Some(Esperado::Vencido);
                }
                Estado::Pendiente(vence) => {
                    if ahora >= limite {
                        return None;
                    }
                    let resto = Duration::from_millis(vence.min(limite) - ahora);
                    registro = self.cambio.wait_timeout(registro, resto).unwrap_or_else(|e| e.into_inner()).0;
                }
            }
        }
    }

    /// Bloquea hasta que el pedido se resuelva, venza o se sepa que no existe.
    #[cfg(test)]
    pub fn esperar(&self, id: u64) -> Esperado {
        loop {
            if let Some(e) = self.esperar_rebanada(id, Duration::from_secs(3600)) {
                return e;
            }
        }
    }
}

/// El registro del proceso del popup.
pub static PENDIENTES: Pendientes = Pendientes::nuevo();

// Modos de falla:
// - Doble resolución: solo la primera cuenta; un id desconocido no resuelve nada.
// - Cierre del popup: resolver_todo deja todo resuelto y no pisa lo ya decidido.
// - Reemplazo por sesión: resuelve los viejos de esa sesión, nunca el nuevo ni los de otra sesión.
// - Vencimiento: un pedido sin decidir pasado su plazo es Vencido; lo resuelto se conserva un rato y después se purga.
// - Sin enganche: un pedido nacido con el popup vence si ningún hook se engancha en la ventana; la interfaz lo ve vencer sin hilos del pipe.
// - Espera concurrente: la decisión llega desde otro hilo; vencer despierta a quien espera; id desconocido no bloquea.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn con(ids: &[(u64, &str)]) -> Registro {
        let mut r = Registro::nuevo();
        for (id, s) in ids {
            r.registrar(*id, s, 1_000, 5_000);
        }
        r
    }

    #[test]
    fn un_pedido_registrado_esta_pendiente_hasta_su_plazo() {
        let r = con(&[(1, "a")]);
        assert_eq!(r.consultar(1, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(1, 5_999), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(1, 6_000), Estado::Vencido);
        assert_eq!(r.consultar(1, 9_000), Estado::Vencido);
    }

    #[test]
    fn un_id_desconocido_no_existe() {
        assert_eq!(con(&[(1, "a")]).consultar(2, 1_000), Estado::Desconocido);
        assert_eq!(Registro::nuevo().consultar(0, 0), Estado::Desconocido);
    }

    #[test]
    fn se_resuelve_una_sola_vez() {
        let mut r = con(&[(1, "a")]);
        assert!(r.resolver(1, Decision::Permitir));
        assert!(!r.resolver(1, Decision::Rechazar));
        assert!(!r.resolver(1, Decision::Permitir));
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::Permitir));
    }

    #[test]
    fn resolver_un_id_desconocido_no_hace_nada() {
        let mut r = con(&[(1, "a")]);
        assert!(!r.resolver(9, Decision::Permitir));
        assert_eq!(r.consultar(1, 1_000), Estado::Pendiente(6_000));
    }

    #[test]
    fn lo_resuelto_queda_resuelto_aunque_pase_el_plazo() {
        let mut r = con(&[(1, "a")]);
        r.resolver(1, Decision::Rechazar);
        assert_eq!(r.consultar(1, 99_000), Estado::Resuelto(Decision::Rechazar));
    }

    #[test]
    fn resolver_todo_deja_todo_resuelto_sin_pisar_lo_decidido() {
        let mut r = con(&[(1, "a"), (2, "b"), (3, "c")]);
        r.resolver(2, Decision::Permitir);
        assert_eq!(r.resolver_todo(Decision::SinDecision), vec![1, 3]);
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::SinDecision));
        assert_eq!(r.consultar(2, 1_000), Estado::Resuelto(Decision::Permitir));
        assert_eq!(r.consultar(3, 1_000), Estado::Resuelto(Decision::SinDecision));
        assert_eq!(r.resolver_todo(Decision::SinDecision), Vec::<u64>::new());
    }

    #[test]
    fn el_reemplazo_por_sesion_resuelve_los_viejos_y_no_el_nuevo() {
        let mut r = con(&[(1, "a"), (2, "a"), (3, "b"), (4, "a")]);
        assert_eq!(r.resolver_sesion("a", 4, Decision::SinDecision), vec![1, 2]);
        assert_eq!(r.consultar(4, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(3, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.resolver_sesion("zzz", 0, Decision::SinDecision), Vec::<u64>::new());
    }

    #[test]
    fn un_id_repetido_reemplaza_al_anterior() {
        let mut r = con(&[(1, "a")]);
        r.resolver(1, Decision::Permitir);
        r.registrar(1, "a", 2_000, 5_000);
        assert_eq!(r.consultar(1, 2_000), Estado::Pendiente(7_000));
        assert_eq!(r.cantidad(), 1);
    }

    #[test]
    fn lo_resuelto_se_purga_pasada_la_retencion_y_lo_pendiente_no() {
        let mut r = con(&[(1, "a"), (2, "b")]);
        r.resolver(1, Decision::Permitir);
        r.registrar(3, "c", 1_000 + RETENCION_MS - 1, 5_000); // todavía retiene el 1
        assert_eq!(r.consultar(1, 1_000), Estado::Resuelto(Decision::Permitir));
        r.registrar(4, "d", 1_000 + 5_000 + RETENCION_MS, 5_000); // ya pasó la retención
        assert_eq!(r.consultar(1, 0), Estado::Desconocido);
        assert_eq!(r.consultar(2, 0), Estado::Desconocido, "el pendiente vencido y viejo también se va");
        assert_eq!(r.cantidad(), 2);
    }

    #[test]
    fn esperar_devuelve_la_decision_que_llega_desde_otro_hilo() {
        let p = Arc::new(Pendientes::nuevo());
        p.registrar(1, "a", 10_000);
        let hilo = {
            let p = Arc::clone(&p);
            std::thread::spawn(move || p.esperar(1))
        };
        std::thread::sleep(Duration::from_millis(30));
        assert!(p.resolver(1, Decision::Permitir));
        assert_eq!(hilo.join().unwrap(), Esperado::Decision(Decision::Permitir));
    }

    #[test]
    fn esperar_lo_ya_resuelto_vuelve_enseguida_y_cualquiera_lo_lee() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 10_000);
        p.resolver(1, Decision::Rechazar);
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::Rechazar));
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::Rechazar));
    }

    #[test]
    fn al_vencer_avisa_una_sola_vez_y_despues_es_sin_decision() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 40);
        let t = std::time::Instant::now();
        assert_eq!(p.esperar(1), Esperado::Vencido);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::SinDecision));
        assert!(!p.resolver(1, Decision::Permitir), "después de vencer ya no se puede permitir");
    }

    #[test]
    fn un_id_desconocido_no_bloquea() {
        assert_eq!(Pendientes::nuevo().esperar(77), Esperado::Desconocido);
    }

    #[test]
    fn resolver_todo_despierta_a_los_que_esperan() {
        let p = Arc::new(Pendientes::nuevo());
        p.registrar(1, "a", 10_000);
        p.registrar(2, "b", 10_000);
        let hilos: Vec<_> = [1u64, 2]
            .into_iter()
            .map(|id| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || p.esperar(id))
            })
            .collect();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(p.resolver_todo(Decision::SinDecision), 2);
        for h in hilos {
            assert_eq!(h.join().unwrap(), Esperado::Decision(Decision::SinDecision));
        }
    }

    #[test]
    fn sin_enganche_el_pedido_vence_en_la_ventana() {
        let mut r = Registro::nuevo();
        r.registrar_sin_enganche(1, "a", 1_000, 300_000, 10_000);
        assert_eq!(r.consultar(1, 10_999), Estado::Pendiente(11_000));
        assert_eq!(r.consultar(1, 11_000), Estado::Vencido);
        assert_eq!(r.consultar(1, 200_000), Estado::Vencido);
    }

    #[test]
    fn al_engancharse_vale_el_plazo_completo() {
        let mut r = Registro::nuevo();
        r.registrar_sin_enganche(1, "a", 1_000, 300_000, 10_000);
        assert!(r.enganchar(1));
        assert_eq!(r.consultar(1, 11_000), Estado::Pendiente(301_000));
        assert_eq!(r.consultar(1, 301_000), Estado::Vencido);
    }

    #[test]
    fn la_ventana_no_alarga_un_plazo_mas_corto() {
        let mut r = Registro::nuevo();
        r.registrar_sin_enganche(1, "a", 1_000, 5_000, 10_000);
        assert_eq!(r.consultar(1, 1_000), Estado::Pendiente(6_000));
        assert_eq!(r.consultar(1, 6_000), Estado::Vencido);
    }

    #[test]
    fn enganchar_algo_resuelto_o_desconocido_no_hace_nada() {
        let mut r = Registro::nuevo();
        r.registrar_sin_enganche(1, "a", 1_000, 300_000, 10_000);
        r.resolver(1, Decision::Rechazar);
        assert!(!r.enganchar(1));
        assert!(!r.enganchar(9));
        assert_eq!(r.consultar(1, 50_000), Estado::Resuelto(Decision::Rechazar));
    }

    #[test]
    fn un_pedido_normal_no_tiene_ventana_de_enganche() {
        let r = con(&[(1, "a")]);
        assert_eq!(r.consultar(1, 5_999), Estado::Pendiente(6_000));
    }

    #[test]
    fn la_interfaz_ve_vencer_un_pedido_sin_enganche_y_lo_deja_resuelto() {
        let p = Pendientes::nuevo();
        p.registrar_inicial(1, "a", 60_000, 40);
        assert!(matches!(p.vigilar(1), Estado::Pendiente(_)));
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(p.vigilar(1), Estado::Vencido);
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::SinDecision));
        assert!(!p.resolver(1, Decision::Permitir), "vencido ya no se puede permitir");
    }

    #[test]
    fn la_interfaz_ve_vencer_el_plazo_aunque_nadie_espere() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 30);
        std::thread::sleep(Duration::from_millis(70));
        assert_eq!(p.vigilar(1), Estado::Vencido);
        assert_eq!(p.vigilar(2), Estado::Desconocido);
    }

    #[test]
    fn vigilar_ve_lo_resuelto_y_no_lo_pisa() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 10_000);
        p.resolver(1, Decision::Permitir);
        assert_eq!(p.vigilar(1), Estado::Resuelto(Decision::Permitir));
    }

    #[test]
    fn esperar_engancha_y_la_ventana_deja_de_correr() {
        let p = Arc::new(Pendientes::nuevo());
        p.registrar_inicial(1, "a", 10_000, 40);
        let hilo = {
            let p = Arc::clone(&p);
            std::thread::spawn(move || p.esperar_rebanada(1, Duration::from_secs(5)))
        };
        std::thread::sleep(Duration::from_millis(120));
        assert!(matches!(p.vigilar(1), Estado::Pendiente(_)), "ya hay un hook esperando");
        assert!(p.resolver(1, Decision::Rechazar));
        assert_eq!(hilo.join().unwrap(), Some(Esperado::Decision(Decision::Rechazar)));
    }

    #[test]
    fn una_rebanada_sin_novedades_vuelve_vacia_a_tiempo() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 60_000);
        let t = std::time::Instant::now();
        assert_eq!(p.esperar_rebanada(1, Duration::from_millis(50)), None);
        assert!(t.elapsed() >= Duration::from_millis(45) && t.elapsed() < Duration::from_secs(2));
        assert!(p.resolver(1, Decision::Permitir), "seguía pendiente");
    }

    #[test]
    fn una_rebanada_ve_vencer_resolver_y_el_id_desconocido() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 30);
        assert_eq!(p.esperar_rebanada(1, Duration::from_secs(5)), Some(Esperado::Vencido));
        assert_eq!(p.esperar_rebanada(1, Duration::from_secs(5)), Some(Esperado::Decision(Decision::SinDecision)));
        assert_eq!(p.esperar_rebanada(7, Duration::from_millis(10)), Some(Esperado::Desconocido));
        p.registrar(2, "b", 10_000);
        p.resolver(2, Decision::Permitir);
        assert_eq!(p.esperar_rebanada(2, Duration::ZERO), Some(Esperado::Decision(Decision::Permitir)));
    }

    #[test]
    fn un_pedido_nuevo_de_la_misma_sesion_resuelve_al_viejo() {
        let p = Pendientes::nuevo();
        p.registrar(1, "a", 10_000);
        p.registrar(2, "b", 10_000);
        p.registrar(3, "a", 10_000);
        assert_eq!(p.esperar(1), Esperado::Decision(Decision::SinDecision));
        assert!(p.resolver(2, Decision::Permitir), "otra sesión sigue pendiente");
        assert!(p.resolver(3, Decision::Permitir), "el nuevo sigue pendiente");
    }

    #[test]
    fn sin_sesion_no_se_pisan_entre_si() {
        let p = Pendientes::nuevo();
        p.registrar(1, "", 10_000);
        p.registrar(2, "", 10_000);
        assert!(p.resolver(1, Decision::Permitir));
    }
}
