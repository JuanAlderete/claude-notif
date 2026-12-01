//! Suma el hook de notificaciones a ~/.claude/settings.json sin tocar lo demás.

use serde_json::Value;

/// Evento y timeout (segundos). El PermissionRequest espera la decisión de la tarjeta: Claude Code no lo corta antes.
pub const EVENTOS: [(&str, u32); 3] = [("Stop", 10), ("Notification", 10), ("PermissionRequest", 360)];

pub fn agregar_hooks(settings: &Value, comando: &str) -> Result<Value, String> {
    let mut copia = settings.clone();
    let raiz = copia.as_object_mut().ok_or("settings.json no es un objeto")?;
    let hooks = raiz.entry("hooks").or_insert_with(|| Value::Object(Default::default()));
    let hooks = hooks.as_object_mut().ok_or("hooks no es un objeto")?;
    for (evento, timeout) in EVENTOS {
        let lista = hooks.entry(evento).or_insert_with(|| Value::Array(vec![]));
        let lista = lista.as_array_mut().ok_or(format!("hooks.{evento} no es una lista"))?;
        let ya_esta = lista.iter().any(|g| {
            g.get("hooks").and_then(Value::as_array).is_some_and(|hs| hs.iter().any(|h| h.get("command").and_then(Value::as_str) == Some(comando)))
        });
        if !ya_esta {
            lista.push(serde_json::json!({ "hooks": [{ "type": "command", "command": comando, "timeout": timeout }] }));
        }
    }
    Ok(copia)
}

// Modos de falla:
// - Vacío: {} o sin "hooks" -> crea Stop, Notification y PermissionRequest (este con timeout 360: espera la decisión).
// - Instalación vieja (sin PermissionRequest): solo se agrega el nuevo.
// - Duplicado: dos instalaciones no repiten la entrada.
// - Preservar: hooks existentes, otros eventos y otras claves quedan iguales y en orden.
// - Forma incorrecta: hooks.Stop que no es lista, o settings que no es objeto -> error (no pisa a ciegas).
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CMD: &str = "\"C:/x/claude-notif.exe\" hook";

    fn nuestro() -> Value {
        con_timeout(10)
    }

    fn con_timeout(t: u32) -> Value {
        json!({ "hooks": [{ "type": "command", "command": CMD, "timeout": t }] })
    }

    #[test]
    fn en_settings_vacio_crea_los_tres_eventos() {
        assert_eq!(
            agregar_hooks(&json!({}), CMD).unwrap(),
            json!({ "hooks": { "Stop": [nuestro()], "Notification": [nuestro()], "PermissionRequest": [con_timeout(360)] } })
        );
    }

    #[test]
    fn el_permiso_espera_mas_que_los_otros_hooks() {
        let r = agregar_hooks(&json!({}), CMD).unwrap();
        let timeout = |evento: &str| r.pointer(&format!("/hooks/{evento}/0/hooks/0/timeout")).and_then(Value::as_u64);
        assert_eq!((timeout("Stop"), timeout("Notification"), timeout("PermissionRequest")), (Some(10), Some(10), Some(360)));
    }

    #[test]
    fn una_instalacion_vieja_recibe_solo_el_hook_nuevo() {
        let vieja = json!({ "hooks": { "Stop": [nuestro()], "Notification": [nuestro()] } });
        let r = agregar_hooks(&vieja, CMD).unwrap();
        assert_eq!(r, json!({ "hooks": { "Stop": [nuestro()], "Notification": [nuestro()], "PermissionRequest": [con_timeout(360)] } }));
        assert_eq!(agregar_hooks(&r, CMD).unwrap(), r);
    }

    #[test]
    fn otro_hook_de_permisos_ajeno_se_respeta() {
        let ajeno = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "mi-guardia" }] });
        let r = agregar_hooks(&json!({ "hooks": { "PermissionRequest": [ajeno] } }), CMD).unwrap();
        assert_eq!(r.pointer("/hooks/PermissionRequest").unwrap(), &json!([ajeno, con_timeout(360)]));
    }

    #[test]
    fn conserva_lo_existente_y_agrega_al_final() {
        let otro = json!({ "matcher": "", "hooks": [{ "type": "command", "command": "gentle-ai review stop-hook" }] });
        let pre = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "x" }] });
        let r = agregar_hooks(&json!({ "theme": "dark", "hooks": { "Stop": [otro], "PreToolUse": [pre] } }), CMD).unwrap();
        assert_eq!(r, json!({ "theme": "dark", "hooks": { "Stop": [otro, nuestro()], "PreToolUse": [pre], "Notification": [nuestro()], "PermissionRequest": [con_timeout(360)] } }));
        let claves: Vec<_> = r.as_object().unwrap().keys().cloned().collect();
        assert_eq!(claves, ["theme", "hooks"]);
    }

    #[test]
    fn dos_veces_no_duplica() {
        let una = agregar_hooks(&json!({}), CMD).unwrap();
        assert_eq!(agregar_hooks(&una, CMD).unwrap(), una);
    }

    #[test]
    fn forma_rara_da_error() {
        assert!(agregar_hooks(&json!({ "hooks": { "Stop": "raro" } }), CMD).unwrap_err().contains("Stop"));
        assert!(agregar_hooks(&json!({ "hooks": { "PermissionRequest": {} } }), CMD).unwrap_err().contains("PermissionRequest"));
        assert!(agregar_hooks(&json!([]), CMD).is_err());
    }
}
