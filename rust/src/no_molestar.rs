//! ¿Conviene mostrar la tarjeta flotante o dejar solo la entrada del Centro de notificaciones?
//! Decisión pura: los datos los lee `win::no_molestar`. Todo lo que no se sabe cuenta como "mostrar".

/// Resultado de `SHQueryUserNotificationState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoUsuario {
    /// QUNS_NOT_PRESENT (1): protector de pantalla o sesión bloqueada.
    PantallaBloqueada,
    /// QUNS_BUSY (2): una app a pantalla completa.
    Ocupado,
    /// QUNS_RUNNING_D3D_FULL_SCREEN (3): juego Direct3D a pantalla completa.
    PantallaCompletaD3d,
    /// QUNS_PRESENTATION_MODE (4).
    Presentacion,
    /// QUNS_ACCEPTS_NOTIFICATIONS (5).
    Disponible,
    /// QUNS_QUIET_TIME (6): la primera hora tras el primer inicio de sesión o una actualización. No es "No molestar".
    HoraSilenciosa,
    /// QUNS_APP (7): corre una app de la Tienda; no implica pantalla completa.
    AppDeTienda,
}

pub fn estado_desde_codigo(codigo: i32) -> Option<EstadoUsuario> {
    match codigo {
        1 => Some(EstadoUsuario::PantallaBloqueada),
        2 => Some(EstadoUsuario::Ocupado),
        3 => Some(EstadoUsuario::PantallaCompletaD3d),
        4 => Some(EstadoUsuario::Presentacion),
        5 => Some(EstadoUsuario::Disponible),
        6 => Some(EstadoUsuario::HoraSilenciosa),
        7 => Some(EstadoUsuario::AppDeTienda),
        _ => None,
    }
}

/// Perfil de "No molestar" / Asistente de concentración.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerfilNoMolestar {
    Apagado,
    SoloPrioridad,
    SoloAlarmas,
}

pub fn perfil_desde_valor(valor: u32) -> Option<PerfilNoMolestar> {
    match valor {
        0 => Some(PerfilNoMolestar::Apagado),
        1 => Some(PerfilNoMolestar::SoloPrioridad),
        2 => Some(PerfilNoMolestar::SoloAlarmas),
        _ => None,
    }
}

/// La pantalla está bloqueada (o con protector): la persona está ausente.
pub fn pantalla_bloqueada(estado: Option<EstadoUsuario>) -> bool {
    estado == Some(EstadoUsuario::PantallaBloqueada)
}

/// true = mostrar la tarjeta; false = solo el Centro de notificaciones.
pub fn mostrar_tarjeta(estado: Option<EstadoUsuario>, perfil: Option<PerfilNoMolestar>) -> bool {
    use EstadoUsuario::*;
    let estado_interrumpe = pantalla_bloqueada(estado) || matches!(estado, Some(Ocupado | PantallaCompletaD3d | Presentacion));
    let no_molestar = matches!(perfil, Some(PerfilNoMolestar::SoloPrioridad | PerfilNoMolestar::SoloAlarmas));
    !(estado_interrumpe || no_molestar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use EstadoUsuario::*;
    use PerfilNoMolestar::*;

    #[test]
    fn codigos_documentados_se_traducen() {
        assert_eq!(estado_desde_codigo(1), Some(PantallaBloqueada));
        assert_eq!(estado_desde_codigo(2), Some(Ocupado));
        assert_eq!(estado_desde_codigo(3), Some(PantallaCompletaD3d));
        assert_eq!(estado_desde_codigo(4), Some(Presentacion));
        assert_eq!(estado_desde_codigo(5), Some(Disponible));
        assert_eq!(estado_desde_codigo(6), Some(HoraSilenciosa));
        assert_eq!(estado_desde_codigo(7), Some(AppDeTienda));
    }

    #[test]
    fn perfiles_conocidos_se_traducen() {
        assert_eq!(perfil_desde_valor(0), Some(Apagado));
        assert_eq!(perfil_desde_valor(1), Some(SoloPrioridad));
        assert_eq!(perfil_desde_valor(2), Some(SoloAlarmas));
    }

    #[test]
    fn disponible_sin_no_molestar_muestra() {
        assert!(mostrar_tarjeta(Some(Disponible), Some(Apagado)));
    }

    #[test]
    fn estados_que_interrumpen_no_muestran() {
        for e in [PantallaBloqueada, Ocupado, PantallaCompletaD3d, Presentacion] {
            assert!(!mostrar_tarjeta(Some(e), Some(Apagado)), "{e:?}");
            assert!(!mostrar_tarjeta(Some(e), None), "{e:?}");
        }
    }

    #[test]
    fn hora_silenciosa_y_app_de_tienda_muestran() {
        assert!(mostrar_tarjeta(Some(HoraSilenciosa), Some(Apagado)));
        assert!(mostrar_tarjeta(Some(AppDeTienda), Some(Apagado)));
    }

    #[test]
    fn no_molestar_activo_no_muestra_aunque_el_estado_este_disponible() {
        assert!(!mostrar_tarjeta(Some(Disponible), Some(SoloPrioridad)));
        assert!(!mostrar_tarjeta(Some(Disponible), Some(SoloAlarmas)));
        assert!(!mostrar_tarjeta(None, Some(SoloAlarmas)));
    }

    #[test]
    fn pantalla_bloqueada_solo_para_no_presente() {
        assert!(pantalla_bloqueada(Some(PantallaBloqueada)));
        for e in [Ocupado, PantallaCompletaD3d, Presentacion, Disponible, HoraSilenciosa, AppDeTienda] {
            assert!(!pantalla_bloqueada(Some(e)), "{e:?}");
        }
        assert!(!pantalla_bloqueada(None));
    }

    // Modos de falla: todo lo desconocido o fallido se resuelve mostrando la tarjeta.
    #[test]
    fn codigos_fuera_de_rango_son_desconocidos() {
        for c in [i32::MIN, -1, 0, 8, 100, i32::MAX] {
            assert_eq!(estado_desde_codigo(c), None, "{c}");
        }
    }

    #[test]
    fn perfiles_fuera_de_rango_son_desconocidos() {
        for v in [3, 4, 255, u32::MAX] {
            assert_eq!(perfil_desde_valor(v), None, "{v}");
        }
    }

    #[test]
    fn todo_desconocido_muestra() {
        assert!(mostrar_tarjeta(None, None));
        assert!(mostrar_tarjeta(None, Some(Apagado)));
        assert!(mostrar_tarjeta(Some(Disponible), None));
    }

    #[test]
    fn pantalla_bloqueada_gana_con_no_molestar_apagado_o_desconocido() {
        assert!(!mostrar_tarjeta(Some(PantallaBloqueada), None));
        assert!(!mostrar_tarjeta(Some(PantallaBloqueada), Some(SoloPrioridad)));
    }
}
