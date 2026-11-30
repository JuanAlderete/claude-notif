//! ¿La ventana al frente es la de VS Code de este proyecto?
//! Título por defecto de VS Code: "[● ]archivo - carpeta - Visual Studio Code" o "carpeta - Visual Studio Code".

pub fn es_ventana_del_proyecto(proceso: &str, titulo: &str, proyecto: &str) -> bool {
    if proyecto.is_empty() || !proceso.eq_ignore_ascii_case("Code.exe") {
        return false;
    }
    // Los segmentos del título van separados por " - "; la carpeta es uno de ellos, entero.
    titulo.trim_start_matches("● ").split(" - ").any(|segmento| segmento == proyecto)
}

/// Entre las ventanas abiertas de VS Code (hwnd, título), la del chat. `nombres` va en orden de preferencia:
/// el worktree (si lo abriste como carpeta propia) y después el repo.
pub fn ventana_vscode(ventanas: &[(i64, String)], nombres: &[&str]) -> Option<i64> {
    nombres.iter().find_map(|nombre| ventanas.iter().find(|(_, titulo)| es_ventana_del_proyecto("Code.exe", titulo, nombre)).map(|(h, _)| *h))
}

// Modos de falla:
// - Otro proceso con el mismo título -> false.
// - Proyecto como prefijo o sufijo de otra carpeta ("notif" vs "notificaciones") -> false.
// - Proyecto vacío -> false.
// - Título con marca de cambios sin guardar "● " -> true.
// - Mayúsculas distintas en el ejecutable -> true.
#[cfg(test)]
mod tests {
    use super::*;

    const VSC: &str = "Code.exe";

    #[test]
    fn reconoce_la_carpeta_en_los_formatos_de_vscode() {
        assert!(es_ventana_del_proyecto(VSC, "aviso.rs - notificaciones - Visual Studio Code", "notificaciones"));
        assert!(es_ventana_del_proyecto(VSC, "● aviso.rs - notificaciones - Visual Studio Code", "notificaciones"));
        assert!(es_ventana_del_proyecto(VSC, "notificaciones - Visual Studio Code", "notificaciones"));
        assert!(es_ventana_del_proyecto("code.EXE", "ordenes - Visual Studio Code", "ordenes"));
    }

    #[test]
    fn no_confunde_carpetas_parecidas() {
        assert!(!es_ventana_del_proyecto(VSC, "x.rs - notificaciones2 - Visual Studio Code", "notificaciones"));
        assert!(!es_ventana_del_proyecto(VSC, "x.rs - notif - Visual Studio Code", "notificaciones"));
        assert!(!es_ventana_del_proyecto(VSC, "notificaciones.md - otra - Visual Studio Code", "notificaciones"));
    }

    fn v(h: i64, t: &str) -> (i64, String) {
        (h, t.into())
    }

    #[test]
    fn elige_la_ventana_del_repo_entre_varias() {
        let vs = [v(1, "a.ts - ordenes - Visual Studio Code"), v(2, "Retiro de stock - pedidos-web - Visual Studio Code")];
        assert_eq!(ventana_vscode(&vs, &["diseno-facturacion", "pedidos-web"]), Some(2));
    }

    #[test]
    fn prefiere_el_worktree_abierto_como_carpeta_propia() {
        let vs = [v(2, "pedidos-web - Visual Studio Code"), v(3, "x.rs - diseno-facturacion - Visual Studio Code")];
        assert_eq!(ventana_vscode(&vs, &["diseno-facturacion", "pedidos-web"]), Some(3));
    }

    #[test]
    fn sin_ventana_del_proyecto_no_elige_ninguna() {
        assert_eq!(ventana_vscode(&[v(1, "a.ts - ordenes - Visual Studio Code")], &["pedidos-web"]), None);
        assert_eq!(ventana_vscode(&[], &["pedidos-web"]), None);
        assert_eq!(ventana_vscode(&[v(1, " - Visual Studio Code")], &[""]), None);
    }

    #[test]
    fn otro_proceso_o_proyecto_vacio_no_cuenta() {
        assert!(!es_ventana_del_proyecto("WindowsTerminal.exe", "notificaciones - Visual Studio Code", "notificaciones"));
        assert!(!es_ventana_del_proyecto(VSC, " - Visual Studio Code", ""));
    }
}
