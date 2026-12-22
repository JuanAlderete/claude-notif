//! Dónde vive el chat que avisó: la extensión de VS Code, una ventana de terminal concreta, o no se sabe.
//! Lo decide el hook con lo que puede ver de su propio proceso; el popup lo usa para el clic y para el foco.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origen {
    /// La extensión o la terminal integrada de VS Code: el clic enfoca la ventana del proyecto.
    Vscode,
    /// Una terminal (Windows Terminal, conhost, ...): el clic trae esa ventana. `titulo` es el de la pestaña
    /// del chat si se pudo leer (vacío si no).
    Ventana { hwnd: i64, titulo: String },
    /// Un hilo de la app Delta: el clic abre `delta://thread/<hilo>`, que trae Delta al frente en ese chat.
    Delta { hilo: String },
    /// No se encontró: el clic solo cierra la tarjeta (nunca abre VS Code por las dudas).
    Ninguno,
}

/// Un proceso de la cadena de padres del hook, del más cercano al más lejano.
pub struct Ancestro {
    pub exe: String,
    /// Ventana principal visible del proceso, si tiene.
    pub ventana: Option<i64>,
}

/// La cadena de procesos de la que cuelga el hook, del más cercano al más lejano (a lo sumo 12). Parte del padre del
/// propio hook o, si el agente dio el pid de su proceso (y existe), de ese proceso, que entra en la cadena.
/// Un pid ya visto o un padre muerto cortan la cadena.
pub fn cadena_de_padres(propio: u32, dado: Option<u32>, procs: &HashMap<u32, (u32, String)>, ventanas: &HashMap<u32, Vec<i64>>) -> Vec<Ancestro> {
    let ancestro = |pid: u32, exe: &str| Ancestro { exe: exe.to_string(), ventana: ventanas.get(&pid).and_then(|v| v.first().copied()) };
    let mut ancestros = vec![];
    let mut vistos = HashSet::new();
    let mut pid = propio;
    if let Some((d, (_, exe))) = dado.filter(|d| *d != 0).and_then(|d| procs.get(&d).map(|p| (d, p))) {
        vistos.insert(d);
        ancestros.push(ancestro(d, exe));
        pid = d;
    }
    while let Some((padre, _)) = procs.get(&pid) {
        if !vistos.insert(*padre) || ancestros.len() >= 12 {
            break;
        }
        let Some((_, exe)) = procs.get(padre) else { break };
        ancestros.push(ancestro(*padre, exe));
        pid = *padre;
    }
    ancestros
}

/// El id de un hilo de Delta va en una URI y en una línea de comandos: solo letras, números, `-` y `_`.
pub fn hilo_valido(hilo: &str) -> bool {
    (1..=128).contains(&hilo.len()) && hilo.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// El chat corre dentro de Delta (`CLAUDE_CODE_ENTRYPOINT=delta`) y el entorno trae el id de su hilo
/// (`DELTA_CURRENT_THREAD_ID`): el clic puede ir a ese hilo, no solo a la ventana de la app.
pub fn de_delta(entrypoint: Option<&str>, hilo: Option<&str>) -> Option<Origen> {
    let hilo = hilo.filter(|h| hilo_valido(h))?;
    (entrypoint == Some("delta")).then(|| Origen::Delta { hilo: hilo.to_string() })
}

pub fn elegir(
    entrypoint: Option<&str>,
    consola: Option<(i64, String)>,
    ancestros: &[Ancestro],
    terminales: &[i64],
    git_bash: &dyn Fn() -> Option<(i64, String)>,
) -> Origen {
    let es = |a: &Ancestro, exe: &str| a.exe.eq_ignore_ascii_case(exe);
    if entrypoint == Some("claude-vscode") || ancestros.iter().any(|a| es(a, "Code.exe")) {
        return Origen::Vscode;
    }
    if let Some((hwnd, titulo)) = consola {
        return Origen::Ventana { hwnd, titulo };
    }
    if let Some(hwnd) = ancestros.iter().filter(|a| !es(a, "explorer.exe")).find_map(|a| a.ventana) {
        return Origen::Ventana { hwnd, titulo: String::new() };
    }
    // Git Bash va antes que «la única Windows Terminal»: con una terminal cualquiera abierta, el chat de mintty
    // terminaba en ella sin que su título se mirara nunca. Se consulta recién acá porque leer el título cuesta.
    if let Some((hwnd, titulo)) = git_bash() {
        return Origen::Ventana { hwnd, titulo };
    }
    match terminales {
        [hwnd] => Origen::Ventana { hwnd: *hwnd, titulo: String::new() },
        _ => Origen::Ninguno,
    }
}

fn sin_marca(t: &str) -> &str {
    t.trim_start_matches(|c: char| !c.is_alphanumeric()).trim_end()
}

/// ¿Es la misma pestaña? Claude antepone un spinner o una marca ("⠂ ", "✳ ") que cambia todo el tiempo.
pub fn mismo_titulo(a: &str, b: &str) -> bool {
    let (a, b) = (sin_marca(a), sin_marca(b));
    !a.is_empty() && a == b
}

/// ¿La ventana tiene el título esperado? Si el esperado termina en «…» (opencode lo recorta), alcanza con que la
/// ventana empiece igual: así no depende del corte exacto de cada versión de opencode.
fn coincide(titulo: &str, esperado: &str) -> bool {
    match esperado.strip_suffix('…') {
        Some(comienzo) => {
            let comienzo = sin_marca(comienzo);
            !comienzo.is_empty() && sin_marca(titulo).starts_with(comienzo)
        }
        None => mismo_titulo(titulo, esperado),
    }
}

/// La ÚNICA ventana con el título esperado, con el título tal como lo ve Windows. Si coinciden varias no se elige
/// ninguna: el orden de la lista sale de un HashMap, así que "la primera" sería al azar.
fn ventana_por_titulo(ventanas: &[(i64, String)], esperado: &str) -> Option<(i64, String)> {
    let mut iguales = ventanas.iter().filter(|(_, titulo)| coincide(titulo, esperado));
    match (iguales.next(), iguales.next()) {
        (Some(ventana), None) => Some(ventana.clone()),
        _ => None,
    }
}

/// Entre las ventanas de Git Bash: la del título que el agente le puso. Si coinciden varias, ninguna. Si no coincide
/// ninguna y hay una sola, esa, pero sólo si el agente corre en Git Bash (`en_git_bash`): si no, sería la ventana de
/// otro. Con varias sin coincidencia no se adivina (el dueño eligió no llevar a la ventana equivocada).
pub fn elegir_mintty(ventanas: &[(i64, String)], titulo_esperado: &dyn Fn() -> Option<String>, en_git_bash: bool) -> Option<(i64, String)> {
    // Leer el título cuesta (el transcript): sin ninguna ventana de mintty no hay nada que comparar.
    if ventanas.is_empty() {
        return None;
    }
    let titulo_esperado = titulo_esperado();
    let titulo_esperado = titulo_esperado.as_deref();
    // Si coinciden varias, `ventana_por_titulo` da None y hay al menos dos ventanas: el salto a «la única» no aplica.
    let por_titulo = titulo_esperado.filter(|t| !t.is_empty()).and_then(|t| ventana_por_titulo(ventanas, t));
    por_titulo.or_else(|| match ventanas {
        [unica] if en_git_bash => Some(unica.clone()),
        _ => None,
    })
}

/// ¿El agente corre en una ventana de Git Bash (mintty)? Lo dice `TERM_PROGRAM=mintty`, que pone la terminal y hereda
/// el hook. `MSYSTEM` NO sirve: el `bash.exe` de Git la define por su cuenta (medido: UCRT64 sin que nadie la ponga),
/// también cuando Claude Code lo usa para correr el hook desde Windows Terminal.
pub fn corre_en_git_bash(term_program: Option<&str>) -> bool {
    term_program.is_some_and(|t| t.eq_ignore_ascii_case("mintty"))
}

// Modos de falla:
// - Extensión de VS Code o VS Code entre los padres -> Vscode, aunque haya consola.
// - Consola con ventana dueña -> esa ventana y su título.
// - Sin consola: el primer padre con ventana, salteando explorer.exe (el escritorio no es la terminal).
// - Nada de lo anterior y una sola terminal abierta -> esa; con varias o ninguna -> Ninguno.
// - Títulos: spinner distinto, sin spinner, vacíos, distintos.
#[cfg(test)]
mod tests {
    use super::*;

    fn a(exe: &str, ventana: Option<i64>) -> Ancestro {
        Ancestro { exe: exe.into(), ventana }
    }

    type Procesos = HashMap<u32, (u32, String)>;
    type Ventanas = HashMap<u32, Vec<i64>>;

    fn procs(filas: &[(u32, u32, &str)]) -> Procesos {
        filas.iter().map(|(p, padre, exe)| (*p, (*padre, exe.to_string()))).collect()
    }
    fn exes(c: &[Ancestro]) -> Vec<&str> {
        c.iter().map(|a| a.exe.as_str()).collect()
    }
    fn sin_ventanas() -> Ventanas {
        HashMap::new()
    }

    #[test]
    fn la_cadena_del_hook_parte_de_su_padre() {
        let ps = procs(&[(1, 0, "explorer.exe"), (2, 1, "WindowsTerminal.exe"), (3, 2, "pwsh.exe"), (4, 3, "claude.exe"), (5, 4, "claude-notif.exe")]);
        let ventanas: Ventanas = [(2, vec![77, 78])].into();
        let c = cadena_de_padres(5, None, &ps, &ventanas);
        assert_eq!(exes(&c), ["claude.exe", "pwsh.exe", "WindowsTerminal.exe", "explorer.exe"]);
        assert_eq!(c.iter().map(|a| a.ventana).collect::<Vec<_>>(), [None, None, Some(77), None]);
    }

    #[test]
    fn con_un_pid_la_cadena_parte_de_ese_proceso_y_lo_incluye() {
        let ps = procs(&[
            (1, 0, "explorer.exe"), (2, 1, "WindowsTerminal.exe"), (3, 2, "pwsh.exe"), (4, 3, "opencode.exe"),
            (9, 8, "otro.exe"), (8, 1, "OtraTerminal.exe"), (5, 9, "claude-notif.exe"),
        ]);
        let c = cadena_de_padres(5, Some(4), &ps, &sin_ventanas());
        assert_eq!(exes(&c), ["opencode.exe", "pwsh.exe", "WindowsTerminal.exe", "explorer.exe"]);
    }

    #[test]
    fn un_pid_inexistente_o_cero_vuelve_a_la_cadena_propia() {
        let ps = procs(&[(1, 0, "explorer.exe"), (2, 1, "pwsh.exe"), (3, 2, "claude-notif.exe")]);
        for pid in [Some(99), Some(0)] {
            let c = cadena_de_padres(3, pid, &ps, &sin_ventanas());
            assert_eq!(exes(&c), ["pwsh.exe", "explorer.exe"], "{pid:?}");
        }
    }

    #[test]
    fn la_cadena_corta_ante_un_ciclo_un_padre_muerto_o_doce_ancestros() {
        let ciclo = procs(&[(1, 2, "a.exe"), (2, 1, "b.exe"), (3, 1, "claude-notif.exe")]);
        assert_eq!(exes(&cadena_de_padres(3, None, &ciclo, &sin_ventanas())), ["a.exe", "b.exe"]);
        let huerfano = procs(&[(3, 50, "claude-notif.exe")]);
        assert!(cadena_de_padres(3, None, &huerfano, &sin_ventanas()).is_empty());
        let larga: Procesos = (1..=40).map(|p| (p, (p + 1, format!("p{p}.exe")))).collect();
        assert_eq!(cadena_de_padres(1, None, &larga, &sin_ventanas()).len(), 12);
        assert_eq!(cadena_de_padres(1, Some(5), &larga, &sin_ventanas()).len(), 12);
    }

    #[test]
    fn la_extension_de_vscode_gana_siempre() {
        assert_eq!(elegir(Some("claude-vscode"), Some((5, "x".into())), &[a("WindowsTerminal.exe", Some(7))], &[7], &|| None), Origen::Vscode);
    }

    #[test]
    fn vscode_entre_los_padres_es_su_terminal_integrada() {
        assert_eq!(elegir(Some("cli"), Some((5, "x".into())), &[a("bash.exe", None), a("Code.exe", Some(3))], &[], &|| None), Origen::Vscode);
    }

    #[test]
    fn la_consola_da_la_ventana_y_la_pestana() {
        let o = elegir(Some("cli"), Some((5, "⠂ Notificaciones".into())), &[a("WindowsTerminal.exe", Some(7))], &[7], &|| None);
        assert_eq!(o, Origen::Ventana { hwnd: 5, titulo: "⠂ Notificaciones".into() });
    }

    #[test]
    fn sin_consola_sube_hasta_el_primer_padre_con_ventana() {
        let cadena = [a("claude-notif.exe", None), a("powershell.exe", None), a("WindowsTerminal.exe", Some(7)), a("explorer.exe", Some(1))];
        assert_eq!(elegir(Some("cli"), None, &cadena, &[7, 8], &|| None), Origen::Ventana { hwnd: 7, titulo: String::new() });
    }

    #[test]
    fn el_escritorio_no_cuenta_como_terminal() {
        assert_eq!(elegir(Some("cli"), None, &[a("cmd.exe", None), a("explorer.exe", Some(1))], &[9], &|| None), Origen::Ventana { hwnd: 9, titulo: String::new() });
        assert_eq!(elegir(None, None, &[a("EXPLORER.EXE", Some(1))], &[], &|| None), Origen::Ninguno);
    }

    #[test]
    fn sin_pistas_y_varias_terminales_no_adivina() {
        assert_eq!(elegir(Some("cli"), None, &[a("claude.exe", None)], &[9, 10], &|| None), Origen::Ninguno);
        assert_eq!(elegir(None, None, &[], &[], &|| None), Origen::Ninguno);
    }

    // #13 · El orden: consola, padre con ventana, Git Bash por título, y recién al final la única Windows Terminal.
    // Modos de falla:
    // - ORDER: con una Windows Terminal abierta, el chat de Git Bash terminaba en ella (el título nunca se miraba).
    // - LAZY: si la consola o un padre ya alcanzan, no se paga la lectura del título.
    // - ABSENT: sin Git Bash, sigue la única Windows Terminal como antes.
    #[test]
    fn la_ventana_de_git_bash_gana_a_la_unica_windows_terminal() {
        let git_bash = || Some((3, "✳ Chat".to_string()));
        assert_eq!(elegir(Some("cli"), None, &[a("claude.exe", None)], &[7], &git_bash), Origen::Ventana { hwnd: 3, titulo: "✳ Chat".into() });
    }

    #[test]
    fn sin_git_bash_sigue_la_unica_windows_terminal() {
        assert_eq!(elegir(Some("cli"), None, &[a("claude.exe", None)], &[7], &|| None), Origen::Ventana { hwnd: 7, titulo: String::new() });
    }

    #[test]
    fn con_consola_o_padre_con_ventana_no_se_busca_en_git_bash() {
        let llamadas = std::cell::Cell::new(0);
        let git_bash = || {
            llamadas.set(llamadas.get() + 1);
            Some((3, "x".to_string()))
        };
        assert_eq!(elegir(Some("cli"), Some((5, "t".into())), &[], &[7], &git_bash), Origen::Ventana { hwnd: 5, titulo: "t".into() });
        assert_eq!(elegir(Some("cli"), None, &[a("WindowsTerminal.exe", Some(8))], &[7], &git_bash), Origen::Ventana { hwnd: 8, titulo: String::new() });
        assert_eq!(llamadas.get(), 0);
    }

    #[test]
    fn titulos_iguales_salvo_el_spinner() {
        assert!(mismo_titulo("⠂ Notificaciones de Claude Code", "✳ Notificaciones de Claude Code"));
        assert!(mismo_titulo("⠐ Notificaciones", "Notificaciones"));
        assert!(!mismo_titulo("⠂ Notificaciones", "⠂ Otra sesión"));
        assert!(!mismo_titulo("", "Notificaciones"));
        assert!(!mismo_titulo("⠂ ", "✳ "));
    }

    #[test]
    fn la_ventana_se_encuentra_por_su_titulo() {
        let ventanas = [
            (1, "OC | Otra sesión".to_string()),
            (2, "OC | Notificaciones Claude/opencode con Gi…\u{a0}\u{a0}".to_string()),
        ];
        let esperado = crate::opencode::titulo_en_ventana("Notificaciones Claude/opencode con Git Bash");
        assert_eq!(ventana_por_titulo(&ventanas, &esperado).map(|(h, _)| h), Some(2));
    }

    #[test]
    fn el_titulo_de_claude_se_encuentra_sin_la_marca_ni_el_relleno() {
        let ventanas = [(7, "✳ Key duplicada loose:9 en E2E\u{a0}\u{a0}\u{a0}".to_string())];
        let r = ventana_por_titulo(&ventanas, "Key duplicada loose:9 en E2E");
        assert_eq!(r.as_ref().map(|(h, _)| *h), Some(7));
        assert_eq!(r.map(|(_, t)| t), Some("✳ Key duplicada loose:9 en E2E\u{a0}\u{a0}\u{a0}".to_string()));
    }

    #[test]
    fn sin_titulo_igual_no_elige_ventana() {
        assert_eq!(ventana_por_titulo(&[(1, "Otra".into())], "Key"), None);
        assert_eq!(ventana_por_titulo(&[(1, String::new())], ""), None);
        assert_eq!(ventana_por_titulo(&[], "Key"), None);
    }

    #[test]
    fn entre_las_ventanas_de_git_bash_gana_la_del_titulo() {
        let ventanas = [(1, "OC | Otra".to_string()), (2, "✳ Key duplicada".to_string())];
        assert_eq!(elegir_mintty(&ventanas, &|| Some("Key duplicada".into()), true).map(|(h, _)| h), Some(2));
    }

    // Modos de falla de elegir_mintty (#13, revisión):
    // - DUPLICATE: dos ventanas con el mismo título -> se elegía cualquiera (orden de un HashMap).
    // - DENIED: sin coincidencia, «la única ventana de Git Bash» aunque el chat no corra en Git Bash.
    // - WRONG SHAPE: el título de opencode recortado con «…» se encuentra por su comienzo.
    #[test]
    fn dos_ventanas_con_el_mismo_titulo_no_eligen_ninguna() {
        let ventanas = [(1, "✳ Chat".to_string()), (2, "⠂ Chat".to_string())];
        assert_eq!(elegir_mintty(&ventanas, &|| Some("Chat".into()), true), None);
    }

    #[test]
    fn fuera_de_git_bash_no_salta_a_la_unica_ventana() {
        let una = [(9, "Otra".to_string())];
        assert_eq!(elegir_mintty(&una, &|| Some("Nada".into()), false), None);
        assert_eq!(elegir_mintty(&una, &|| None, false), None);
    }

    #[test]
    fn fuera_de_git_bash_el_titulo_exacto_igual_vale() {
        let ventanas = [(1, "Otra".to_string()), (2, "✳ Chat".to_string())];
        assert_eq!(elegir_mintty(&ventanas, &|| Some("Chat".into()), false).map(|(h, _)| h), Some(2));
    }

    #[test]
    fn el_titulo_recortado_de_opencode_se_encuentra_por_su_comienzo() {
        let ventanas = [(1, "OC | Otra cosa".to_string()), (2, "OC | Notificaciones Claude/opencode con Git Bash".to_string())];
        assert_eq!(elegir_mintty(&ventanas, &|| Some("OC | Notificaciones Claude/opencode con Gi…".into()), false).map(|(h, _)| h), Some(2));
        // Dos que empiezan igual: no se adivina.
        let dos = [(1, "OC | Notificaciones A".to_string()), (2, "OC | Notificaciones B".to_string())];
        assert_eq!(elegir_mintty(&dos, &|| Some("OC | Notificaciones…".into()), true), None);
    }

    #[test]
    fn sin_ventanas_de_git_bash_no_se_lee_el_titulo() {
        // Leer el título cuesta (el transcript): sin ninguna ventana de mintty no hay nada que comparar.
        let lecturas = std::cell::Cell::new(0);
        let titulo = || {
            lecturas.set(lecturas.get() + 1);
            Some("Chat".to_string())
        };
        assert_eq!(elegir_mintty(&[], &titulo, true), None);
        assert_eq!(lecturas.get(), 0);
    }

    #[test]
    fn git_bash_se_reconoce_por_su_entorno() {
        // El bash.exe de Git pone MSYSTEM por su cuenta (medido: UCRT64 sin que nadie lo defina), también cuando
        // Claude Code lo usa para correr el hook desde Windows Terminal: no prueba que el chat esté en mintty.
        assert!(corre_en_git_bash(Some("mintty")));
        assert!(corre_en_git_bash(Some("MINTTY")));
        assert!(!corre_en_git_bash(None));
        assert!(!corre_en_git_bash(Some("")));
        assert!(!corre_en_git_bash(Some("vscode")));
    }

    #[test]
    fn sin_titulo_o_sin_coincidencia_va_a_la_unica_ventana() {
        let una = [(9, "Otra".to_string())];
        assert_eq!(elegir_mintty(&una, &|| None, true).map(|(h, _)| h), Some(9));
        assert_eq!(elegir_mintty(&una, &|| Some("Nada".into()), true).map(|(h, _)| h), Some(9));
        let dos = [(1, "a".to_string()), (2, "b".to_string())];
        assert_eq!(elegir_mintty(&dos, &|| Some("Nada".into()), true), None);
        assert_eq!(elegir_mintty(&dos, &|| None, true), None);
        assert_eq!(elegir_mintty(&[], &|| Some("x".into()), true), None);
    }

    #[test]
    fn un_chat_de_delta_lleva_su_hilo() {
        let hilo = "ksQQqb9RmD7TQBqyl5jBz38EuZLOAAxCi5IBxBAwi-_mRCBEOaGwQm5NiIyz";
        assert_eq!(de_delta(Some("delta"), Some(hilo)), Some(Origen::Delta { hilo: hilo.into() }));
    }

    #[test]
    fn sin_entrypoint_delta_o_sin_hilo_valido_no_es_delta() {
        assert_eq!(de_delta(Some("cli"), Some("abc")), None);
        assert_eq!(de_delta(Some("claude-vscode"), Some("abc")), None);
        assert_eq!(de_delta(None, Some("abc")), None);
        assert_eq!(de_delta(Some("delta"), None), None);
        for malo in ["", "a/b", "a b", "a&b=1", "a%20b", "a\"b", "a\nb", "..", &"x".repeat(129)] {
            assert_eq!(de_delta(Some("delta"), Some(malo)), None, "{malo:?}");
        }
    }

    #[test]
    fn un_hilo_de_delta_no_es_una_ventana_ni_un_hilo_vacio() {
        assert_ne!(Origen::Delta { hilo: "a".into() }, Origen::Ninguno);
        assert_ne!(Origen::Delta { hilo: "a".into() }, Origen::Delta { hilo: "b".into() });
    }
}
