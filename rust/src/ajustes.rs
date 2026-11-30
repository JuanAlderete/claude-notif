//! Suma el hook de notificaciones a ~/.claude/settings.json sin tocar lo demás.

use serde_json::Value;

pub const EVENTOS: [&str; 2] = ["Stop", "Notification"];

pub fn agregar_hooks(settings: &Value, comando: &str) -> Result<Value, String> {
    let mut copia = settings.clone();
    let raiz = copia.as_object_mut().ok_or("settings.json no es un objeto")?;
    let hooks = raiz.entry("hooks").or_insert_with(|| Value::Object(Default::default()));
    let hooks = hooks.as_object_mut().ok_or("hooks no es un objeto")?;
    for evento in EVENTOS {
        let lista = hooks.entry(evento).or_insert_with(|| Value::Array(vec![]));
        let lista = lista.as_array_mut().ok_or(format!("hooks.{evento} no es una lista"))?;
        let ya_esta = lista.iter().any(|g| {
            g.get("hooks").and_then(Value::as_array).is_some_and(|hs| hs.iter().any(|h| h.get("command").and_then(Value::as_str) == Some(comando)))
        });
        if !ya_esta {
            lista.push(serde_json::json!({ "hooks": [{ "type": "command", "command": comando, "timeout": 10 }] }));
        }
    }
    Ok(copia)
}

// Modos de falla:
// - Vacío: {} o sin "hooks" -> crea Stop y Notification.
// - Duplicado: dos instalaciones no repiten la entrada.
// - Preservar: hooks existentes, otros eventos y otras claves quedan iguales y en orden.
// - Forma incorrecta: hooks.Stop que no es lista, o settings que no es objeto -> error (no pisa a ciegas).
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CMD: &str = "\"C:/x/claude-notif.exe\" hook";

    fn nuestro() -> Value {
        json!({ "hooks": [{ "type": "command", "command": CMD, "timeout": 10 }] })
    }

    #[test]
    fn en_settings_vacio_crea_los_dos_eventos() {
        assert_eq!(agregar_hooks(&json!({}), CMD).unwrap(), json!({ "hooks": { "Stop": [nuestro()], "Notification": [nuestro()] } }));
    }

    #[test]
    fn conserva_lo_existente_y_agrega_al_final() {
        let otro = json!({ "matcher": "", "hooks": [{ "type": "command", "command": "gentle-ai review stop-hook" }] });
        let pre = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "x" }] });
        let r = agregar_hooks(&json!({ "theme": "dark", "hooks": { "Stop": [otro], "PreToolUse": [pre] } }), CMD).unwrap();
        assert_eq!(r, json!({ "theme": "dark", "hooks": { "Stop": [otro, nuestro()], "PreToolUse": [pre], "Notification": [nuestro()] } }));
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
        assert!(agregar_hooks(&json!([]), CMD).is_err());
    }
}
