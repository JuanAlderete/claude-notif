import { test } from "node:test"
import assert from "node:assert/strict"
import { armarPayload, interpretar, nuevoEstado, recortar } from "./claude-notif.ts"

// Eventos V2 de opencode 2.4.3 (formas observadas con el probe, ver odd/tasks/opencode-support.md).
const S1 = "ses_aaa"
const ev = (type: string, data: unknown, extra: object = {}) => ({ id: "evt_1", created: 0, type, data, ...extra })
const inicia = (s = S1) => ev("session.execution.started", { sessionID: s })
const termina = (s = S1) => ev("session.execution.succeeded", { sessionID: s })
const texto = (t: string, s = S1) => ev("session.text.ended", { sessionID: s, assistantMessageID: "m", ordinal: 0, text: t })
const creada = (s: string, extra: object = {}, dir = "C:\\repo") =>
  ev("session.created", { sessionID: s, location: { directory: dir }, ...extra }, { location: { directory: dir } })

test("un turno: started -> text -> succeeded da duración en segundos y el último texto", () => {
  const e = nuevoEstado()
  assert.equal(interpretar(e, inicia(), 1_000), null)
  assert.equal(interpretar(e, texto("primero"), 2_000), null)
  assert.equal(interpretar(e, texto("listo, 3 archivos"), 5_000), null)
  const r = interpretar(e, termina(), 13_400)
  assert.deepEqual(r, { tipo: "turno", sesion: S1, duracion: 12, texto: "listo, 3 archivos", fallo: undefined })
})

test("otro turno de otra sesión da otra duración (triangulación)", () => {
  const e = nuevoEstado()
  interpretar(e, inicia("ses_b"), 0)
  interpretar(e, texto("x", "ses_b"), 10)
  const r = interpretar(e, termina("ses_b"), 90_999)
  assert.equal(r.duracion, 90)
  assert.equal(r.sesion, "ses_b")
})

test("el estado del turno se borra al terminar: un segundo succeeded sin started no avisa otra vez", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 0)
  interpretar(e, texto("hola"), 1)
  interpretar(e, termina(), 5_000)
  assert.equal(interpretar(e, termina(), 99_000), null)
})

test("error seguido de succeeded en el mismo turno avisa una sola vez", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 0)
  const primero = interpretar(e, ev("session.execution.failed", { sessionID: S1, error: { message: "boom" } }), 1_000)
  assert.equal(primero?.tipo, "turno")
  assert.equal(interpretar(e, termina(), 1_001), null)
})

test("un turno nuevo (started) vuelve a avisar después de uno ya cerrado", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 0)
  interpretar(e, termina(), 1_000)
  interpretar(e, inicia(), 2_000)
  assert.equal(interpretar(e, termina(), 5_000)?.duracion, 3)
})

test("succeeded sin started: sin duración, no revienta", () => {
  const r = interpretar(nuevoEstado(), termina(), 5_000)
  assert.equal(r.tipo, "turno")
  assert.equal(r.duracion, undefined)
})

test("duración 0 y borde de segundo exacto", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 1_000)
  assert.equal(interpretar(e, termina(), 1_000).duracion, 0)
  interpretar(e, inicia(), 1_000)
  assert.equal(interpretar(e, termina(), 2_000).duracion, 1)
})

test("reloj hacia atrás no da duración negativa", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 5_000)
  assert.equal(interpretar(e, termina(), 1_000).duracion, 0)
})

test("failed da turno con fallo y el mensaje del error", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 0)
  const r = interpretar(e, ev("session.execution.failed", { sessionID: S1, error: { type: "api", message: "rate limit" } }), 4_000)
  assert.deepEqual(r, { tipo: "turno", sesion: S1, duracion: 4, texto: "", fallo: "rate limit" })
})

test("failed sin error utilizable igual es fallo (mensaje vacío, no undefined)", () => {
  for (const error of [undefined, null, 5, {}, { message: 7 }]) {
    const r = interpretar(nuevoEstado(), ev("session.execution.failed", { sessionID: S1, error }), 0)
    assert.equal(r.fallo, "", JSON.stringify(error))
  }
})

test("interrupted (el usuario aborta) no notifica, limpia el turno y lo cierra: un succeeded tardío tampoco avisa", () => {
  const e = nuevoEstado()
  interpretar(e, inicia(), 0)
  interpretar(e, texto("a medias"), 1)
  assert.equal(interpretar(e, ev("session.execution.interrupted", { sessionID: S1, reason: "user" }), 2), null)
  assert.equal(interpretar(e, termina(), 9_000), null)
  assert.equal(interpretar(e, ev("session.execution.failed", { sessionID: S1, error: { message: "x" } }), 9_001), null)
  // un turno nuevo vuelve a avisar
  interpretar(e, inicia(), 10_000)
  assert.equal(interpretar(e, termina(), 12_000)?.duracion, 2)
})

test("el texto guardado se acota para no retener mensajes gigantes", () => {
  const e = nuevoEstado()
  interpretar(e, texto("x".repeat(100_000)), 0)
  const r = interpretar(e, termina(), 1)
  assert.ok(r.texto.length <= 2_000, String(r.texto.length))
  assert.ok(r.texto.length > 0)
})

test("eventos desconocidos o malformados se ignoran sin tirar", () => {
  const e = nuevoEstado()
  const raros: unknown[] = [null, undefined, 42, "x", {}, { type: 5 }, ev("mcp.status.changed", { server: "x" }), ev("session.text.delta", { sessionID: S1, delta: "a" }),
    ev("session.execution.started", null), ev("session.execution.started", {}), ev("session.execution.succeeded", { sessionID: 7 }), ev("session.text.ended", { sessionID: S1, text: 9 })]
  for (const r of raros) assert.equal(interpretar(e, r, 0), null, JSON.stringify(r))
})

test("permission.asked con un único recurso arma el permiso con herramienta y acción completa", () => {
  const r = interpretar(nuevoEstado(), ev("permission.asked", { id: "per_1", sessionID: S1, action: "external_directory", resources: ["C:/a/*"], save: [] }), 0)
  assert.deepEqual(r, { tipo: "permiso", sesion: S1, id: "per_1", herramienta: "external_directory", accion: "C:/a/*" })
})

test("permission.asked: la acción es el efecto completo o nada (varios recursos, vacío, no-texto, enorme => sin acción)", () => {
  const accion = (resources: unknown, action = "read", metadata?: unknown) =>
    interpretar(nuevoEstado(), ev("permission.asked", { id: "p", sessionID: S1, action, resources, metadata }), 0)?.accion
  assert.equal(accion(["C:/a/*", "C:/b/*"]), "")
  assert.equal(accion([]), "")
  assert.equal(accion([4]), "")
  assert.equal(accion(["ls", 4]), "")
  assert.equal(accion("ls"), "")
  assert.equal(accion(["x".repeat(1_001)]), "")
  assert.equal(accion(["x".repeat(1_000)]), "x".repeat(1_000))
})

test("permission.asked de bash: un patrón con comodín no es el comando; el comando literal de metadata sí", () => {
  const accion = (resources: unknown, metadata?: unknown) =>
    interpretar(nuevoEstado(), ev("permission.asked", { id: "p", sessionID: S1, action: "bash", resources, metadata }), 0)?.accion
  assert.equal(accion(["git push *"]), "")
  assert.equal(accion(["rm ?.txt"]), "")
  assert.equal(accion(["git push origin"]), "git push origin")
  assert.equal(accion(["git push *"], { command: "git push origin main" }), "git push origin main")
  assert.equal(accion(["git push *"], { command: 5 }), "")
})

test("permission.asked sin recursos ni acción: campos vacíos, sigue siendo un permiso", () => {
  const r = interpretar(nuevoEstado(), ev("permission.asked", { id: "per_2", sessionID: S1 }), 0)
  assert.deepEqual(r, { tipo: "permiso", sesion: S1, id: "per_2", herramienta: "", accion: "" })
})

test("permission.asked sin id o sin sesión se ignora (no se podría responder)", () => {
  assert.equal(interpretar(nuevoEstado(), ev("permission.asked", { sessionID: S1, action: "bash" }), 0), null)
  assert.equal(interpretar(nuevoEstado(), ev("permission.asked", { id: "per_3", action: "bash" }), 0), null)
})

test("recursos que no son texto: no hay acción (antes se filtraba y se unía, mostrando solo una parte del efecto)", () => {
  const r = interpretar(nuevoEstado(), ev("permission.asked", { id: "p", sessionID: S1, action: "bash", resources: ["ls", 4, null, "pwd"] }), 0)
  assert.equal(r.accion, "")
})

test("permission.replied avisa que se resolvió en opencode", () => {
  const r = interpretar(nuevoEstado(), ev("permission.replied", { sessionID: S1, requestID: "per_1", reply: "once" }), 0)
  assert.deepEqual(r, { tipo: "permiso_resuelto", id: "per_1" })
  assert.equal(interpretar(nuevoEstado(), ev("permission.replied", { sessionID: S1 }), 0), null)
})

test("form.created de tipo pregunta usa la descripción del primer campo", () => {
  const form = { id: "frm_1", sessionID: S1, title: "Questions", metadata: { kind: "question" }, fields: [{ key: "q0", title: "Preference", description: "Do you prefer A or B?", type: "string" }] }
  assert.deepEqual(interpretar(nuevoEstado(), ev("form.created", { form }), 0), { tipo: "pregunta", sesion: S1, texto: "Do you prefer A or B?" })
})

test("form.created que no es de tipo pregunta se ignora", () => {
  const f = (metadata: unknown) => ({ form: { id: "f", sessionID: S1, title: "Auth", metadata, fields: [{ key: "k", description: "d" }] } })
  for (const m of [undefined, {}, { kind: "oauth" }, { kind: 5 }, null]) assert.equal(interpretar(nuevoEstado(), ev("form.created", f(m)), 0), null, JSON.stringify(m))
})

test("form.created sin descripción cae al título del campo, luego al del formulario", () => {
  const f = (fields: unknown) => ({ form: { id: "f", sessionID: S1, title: "Questions", metadata: { kind: "question" }, fields } })
  assert.equal(interpretar(nuevoEstado(), ev("form.created", f([{ key: "q", title: "Elegí" }])), 0).texto, "Elegí")
  assert.equal(interpretar(nuevoEstado(), ev("form.created", f([])), 0).texto, "Questions")
  assert.equal(interpretar(nuevoEstado(), ev("form.created", f(undefined)), 0).texto, "Questions")
})

test("form.created sin form o sin sesión se ignora", () => {
  assert.equal(interpretar(nuevoEstado(), ev("form.created", {}), 0), null)
  assert.equal(interpretar(nuevoEstado(), ev("form.created", { form: { id: "f", title: "t" } }), 0), null)
})

test("session.created guarda directorio y padre en el estado; renamed guarda el título", () => {
  const e = nuevoEstado()
  interpretar(e, creada("ses_hijo", { parentID: "ses_padre" }, "C:\\otro"), 0)
  interpretar(e, ev("session.renamed", { sessionID: "ses_hijo", title: "Un título" }), 0)
  assert.deepEqual(e.sesiones.get("ses_hijo"), { directorio: "C:\\otro", padre: "ses_padre", titulo: "Un título" })
})

test("session.created de raíz no tiene padre; renamed de una sesión desconocida NO crea entrada (no es información completa)", () => {
  const e = nuevoEstado()
  interpretar(e, creada("ses_r"), 0)
  assert.equal(e.sesiones.get("ses_r").padre, undefined)
  interpretar(e, ev("session.renamed", { sessionID: "ses_x", title: "T" }), 0)
  assert.equal(e.sesiones.has("ses_x"), false)
})

test("el mapa de sesiones está acotado: no crece sin límite", () => {
  const e = nuevoEstado()
  for (let i = 0; i < 1_000; i++) interpretar(e, creada("ses_" + i), 0)
  assert.ok(e.sesiones.size <= 200, String(e.sesiones.size))
  assert.ok(e.sesiones.has("ses_999"))
  assert.ok(!e.sesiones.has("ses_0"))
})

test("recortar corta por caracteres sin partir un par sustituto", () => {
  assert.equal(recortar("hola", 10), "hola")
  assert.equal(recortar("abcdef", 3), "abc")
  assert.equal(recortar("ab😀cd", 3), "ab")
  assert.equal(recortar("", 5), "")
})

const base = { pid: 4321, directorioPlugin: "C:\\plugin" }

test("payload de terminado trae lo del contrato y omite lo que no hay", () => {
  const p = armarPayload({ tipo: "turno", sesion: S1, duracion: 42, texto: "listo", fallo: undefined }, { directorio: "C:\\repo", titulo: "Mi sesión" }, base)
  assert.deepEqual(p, { agente: "opencode", evento: "terminado", sesion: S1, cwd: "C:\\repo", pid: 4321, titulo: "Mi sesión", resumen: "listo", duracion_segundos: 42 })
})

test("payload de error usa el mensaje del fallo como resumen", () => {
  const p = armarPayload({ tipo: "turno", sesion: S1, duracion: 3, texto: "parcial", fallo: "rate limit" }, { directorio: "C:\\repo" }, base)
  assert.equal(p.evento, "error")
  assert.equal(p.resumen, "rate limit")
  assert.equal(p.titulo, undefined)
})

test("error sin mensaje cae al último texto; sin nada, no hay resumen", () => {
  assert.equal(armarPayload({ tipo: "turno", sesion: S1, texto: "parcial", fallo: "" }, { directorio: "d" }, base).resumen, "parcial")
  assert.equal("resumen" in armarPayload({ tipo: "turno", sesion: S1, texto: "", fallo: "" }, { directorio: "d" }, base), false)
})

test("sin directorio de sesión usa el del plugin; sin ninguno no hay payload", () => {
  assert.equal(armarPayload({ tipo: "turno", sesion: S1, texto: "x" }, {}, base).cwd, "C:\\plugin")
  assert.equal(armarPayload({ tipo: "turno", sesion: S1, texto: "x" }, {}, { pid: 1, directorioPlugin: "" }), null)
})

test("el texto largo se recorta en el payload", () => {
  const p = armarPayload({ tipo: "turno", sesion: S1, texto: "y".repeat(5_000) }, { directorio: "d" }, base)
  assert.ok(p.resumen.length <= 1_000)
})

test("payload de permiso y de pregunta", () => {
  const perm = armarPayload({ tipo: "permiso", sesion: S1, id: "per_1", herramienta: "bash", accion: "git push" }, { directorio: "d" }, base)
  assert.deepEqual(perm, { agente: "opencode", evento: "permiso", sesion: S1, cwd: "d", pid: 4321, herramienta: "bash", accion: "git push" })
  const preg = armarPayload({ tipo: "pregunta", sesion: S1, texto: "¿A o B?" }, { directorio: "d" }, base)
  assert.deepEqual(preg, { agente: "opencode", evento: "pregunta", sesion: S1, cwd: "d", pid: 4321, pregunta: "¿A o B?" })
})

test("todo payload lleva el título de la sesión para enfocar su ventana", () => {
  const info = { directorio: "d", titulo: "Mi sesión" }
  const casos = [
    { tipo: "turno" as const, sesion: S1, texto: "ok", fallo: undefined },
    { tipo: "permiso" as const, sesion: S1, id: "per_1", herramienta: "bash", accion: "git push" },
    { tipo: "pregunta" as const, sesion: S1, texto: "¿A o B?" },
  ]
  for (const caso of casos) assert.equal(armarPayload(caso, info, base).titulo, "Mi sesión", caso.tipo)
})

test("pid inválido se omite", () => {
  for (const pid of [0, -1, NaN, undefined]) {
    const p = armarPayload({ tipo: "pregunta", sesion: S1, texto: "x" }, { directorio: "d" }, { pid: pid as number, directorioPlugin: "" })
    assert.equal("pid" in p, false, String(pid))
  }
})
