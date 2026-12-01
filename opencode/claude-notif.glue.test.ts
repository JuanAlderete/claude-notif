// Pruebas del pegamento: resolver el exe, lanzarlo, leer su decisión y el manejador de eventos completo.
// Las dependencias de borde (spawn, SDK, reloj, registro de errores) se inyectan; no se lanza ningún proceso real.
import { test } from "node:test"
import assert from "node:assert/strict"
import { EventEmitter } from "node:events"
import plugin, { crearManejador, enviarAExe, leerDecision, resolverExe } from "./claude-notif.ts"

const ev = (type: string, data: unknown, extra: object = {}) => ({ id: "evt_1", created: 0, type, data, ...extra })
const inicia = (s: string) => ev("session.execution.started", { sessionID: s })
const termina = (s: string) => ev("session.execution.succeeded", { sessionID: s })
const texto = (t: string, s: string) => ev("session.text.ended", { sessionID: s, text: t })
const creada = (s: string, extra: object = {}, dir = "C:\\repo") => ev("session.created", { sessionID: s, location: { directory: dir }, ...extra })
const dejarCorrer = () => new Promise((r) => setTimeout(r, 5))

test("resolverExe: la constante reemplazada gana si existe", () => {
  const existe = (p: string) => p === "C:\\exe\\a.exe" || p === "C:\\env.exe"
  assert.equal(resolverExe("C:\\exe\\a.exe", { CLAUDE_NOTIF_EXE: "C:\\env.exe" }, existe), "C:\\exe\\a.exe")
})

test("resolverExe: sin reemplazar (placeholder) usa la variable de entorno", () => {
  assert.equal(resolverExe("__CLAUDE_NOTIF_EXE__", { CLAUDE_NOTIF_EXE: "C:\\env.exe" }, () => true), "C:\\env.exe")
})

test("resolverExe: constante reemplazada pero ausente cae a la variable", () => {
  const existe = (p: string) => p === "C:\\env.exe"
  assert.equal(resolverExe("C:\\borrado.exe", { CLAUDE_NOTIF_EXE: "C:\\env.exe" }, existe), "C:\\env.exe")
})

test("resolverExe: nada que exista = null (el plugin se apaga)", () => {
  assert.equal(resolverExe("__CLAUDE_NOTIF_EXE__", {}, () => true), null)
  assert.equal(resolverExe("__CLAUDE_NOTIF_EXE__", { CLAUDE_NOTIF_EXE: "C:\\no.exe" }, () => false), null)
  assert.equal(resolverExe("", { CLAUDE_NOTIF_EXE: "" }, () => true), null)
})

test("leerDecision traduce allow/deny a la respuesta de opencode", () => {
  assert.equal(leerDecision('{"decision":"allow"}\n'), "once")
  assert.equal(leerDecision('{"decision":"deny"}'), "reject")
})

test("leerDecision toma la última línea válida e ignora ruido", () => {
  assert.equal(leerDecision('basura\n{"decision":"deny"}\n\n'), "reject")
  assert.equal(leerDecision('{"decision":"allow"}\nmás basura'), "once")
})

test("leerDecision devuelve null ante nada, basura o decisiones desconocidas", () => {
  for (const salida of ["", "   \n", "hola", "{roto", "[]", "null", '{"decision":"maybe"}', '{"decision":1}', '{"otro":"allow"}', '"allow"']) {
    assert.equal(leerDecision(salida), null, JSON.stringify(salida))
  }
})

// Hijo falso: lo mínimo de ChildProcess que usa enviarAExe.
function hijoFalso() {
  const h: any = new EventEmitter()
  h.stdin = Object.assign(new EventEmitter(), {
    escrito: "",
    cerrado: false,
    write(s: string) { this.escrito += s; return true },
    end(s?: string) { if (s) this.escrito += s; this.cerrado = true },
  })
  h.stdout = new EventEmitter()
  h.stdout.setEncoding = () => {}
  h.matado = false
  h.sinRef = false
  h.kill = () => { h.matado = true; queueMicrotask(() => h.emit("close", null)) }
  h.unref = () => { h.sinRef = true }
  return h
}
function lanzador() {
  const llamadas: any[] = []
  const hijo = hijoFalso()
  const spawn = (exe: string, args: string[], opts: any) => { llamadas.push({ exe, args, opts }); return hijo }
  return { spawn, llamadas, hijo }
}

test("enviarAExe lanza `hook` oculto, escribe el JSON por stdin y suelta el proceso", async () => {
  const { spawn, llamadas, hijo } = lanzador()
  const r = enviarAExe("C:\\x.exe", { agente: "opencode", evento: "pregunta" }, { esperar: false, timeoutMs: 1000, spawn })
  assert.equal(llamadas.length, 1)
  assert.equal(llamadas[0].exe, "C:\\x.exe")
  assert.deepEqual(llamadas[0].args, ["hook"])
  assert.equal(llamadas[0].opts.windowsHide, true)
  assert.deepEqual(JSON.parse(hijo.stdin.escrito), { agente: "opencode", evento: "pregunta" })
  assert.equal(hijo.stdin.cerrado, true)
  assert.equal(hijo.sinRef, true)
  assert.equal(await r.resultado, null)
})

test("enviarAExe con espera junta stdout hasta que el exe cierra", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", { a: 1 }, { esperar: true, timeoutMs: 1000, spawn })
  hijo.stdout.emit("data", '{"decision":')
  hijo.stdout.emit("data", '"allow"}\n')
  hijo.emit("close", 0)
  assert.equal(await r.resultado, '{"decision":"allow"}\n')
  assert.equal(hijo.sinRef, false)
})

test("enviarAExe: si spawn tira, resultado null y no propaga", async () => {
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 1000, spawn: () => { throw new Error("ENOENT") } })
  assert.equal(await r.resultado, null)
})

test("enviarAExe: error del proceso (exe corrupto) da null", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 1000, spawn })
  hijo.emit("error", new Error("spawn EFTYPE"))
  assert.equal(await r.resultado, null)
})

test("enviarAExe: un error de escritura en stdin no tira y el exe sin salida da texto vacío", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 1000, spawn })
  hijo.stdin.emit("error", new Error("EPIPE"))
  hijo.emit("close", 1)
  assert.equal(await r.resultado, "")
})

test("enviarAExe: la salida del hijo se acota a 4 KB (se deja de leer más allá)", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 1000, spawn })
  hijo.stdout.emit("data", "a".repeat(3_000))
  hijo.stdout.emit("data", "b".repeat(3_000))
  hijo.stdout.emit("data", "c".repeat(3_000))
  hijo.emit("close", 0)
  const salida = (await r.resultado) as string
  assert.equal(salida.length, 4_096)
  assert.equal(salida.endsWith("b"), true)
  assert.equal(hijo.stdout.listenerCount("data"), 0)
})

test("enviarAExe: vencido el plazo mata al exe y da null", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 20, spawn })
  assert.equal(await r.resultado, null)
  assert.equal(hijo.matado, true)
})

test("enviarAExe: cancelar mata al exe y da null; cancelar de nuevo es inofensivo", async () => {
  const { spawn, hijo } = lanzador()
  const r = enviarAExe("x", {}, { esperar: true, timeoutMs: 60_000, spawn })
  r.cancelar()
  r.cancelar()
  assert.equal(await r.resultado, null)
  assert.equal(hijo.matado, true)
})

// Manejador completo con dependencias falsas.
function armar(opciones: { obtener?: (id: string) => Promise<any>; responder?: (s: string, id: string, d: string) => Promise<void>; falla?: boolean } = {}) {
  const envios: { payload: any; esperar: boolean; hijo: any }[] = []
  const respuestas: [string, string, string][] = []
  const errores: string[] = []
  let ahora = 0
  const manejar = crearManejador({
    pid: 99,
    directorioPlugin: "C:\\plugin",
    ahora: () => ahora,
    obtenerSesion: opciones.obtener ?? (async () => ({ directorio: "C:\\obtenido" })),
    responder: opciones.responder ?? (async (s: string, id: string, d: string) => { respuestas.push([s, id, d]) }),
    enviar: (payload: any, o: { esperar: boolean }) => {
      if (opciones.falla) throw new Error("no se pudo lanzar")
      const hijo = hijoFalso()
      envios.push({ payload, esperar: o.esperar, hijo })
      let cancelado = false
      const resultado = new Promise<string | null>((res) => {
        hijo.on("close", () => res(cancelado ? null : (hijo.salida ?? null)))
      })
      return { resultado, cancelar: () => { cancelado = true; hijo.emit("close", null) } }
    },
    registrarError: (clase: string) => { errores.push(clase) },
  })
  return { manejar, envios, respuestas, errores, avanzar: (ms: number) => { ahora = ms } }
}

test("un turno de sesión raíz lanza un `terminado` sin esperar respuesta", async () => {
  const { manejar, envios, avanzar } = armar()
  await manejar(creada("ses_r"))
  await manejar(inicia("ses_r"))
  await manejar(texto("hecho", "ses_r"))
  avanzar(75_000)
  await manejar(termina("ses_r"))
  assert.equal(envios.length, 1)
  assert.equal(envios[0].esperar, false)
  assert.deepEqual(envios[0].payload, { agente: "opencode", evento: "terminado", sesion: "ses_r", cwd: "C:\\repo", pid: 99, resumen: "hecho", duracion_segundos: 75 })
})

test("una sesión de subagente (con padre) no avisa", async () => {
  const { manejar, envios } = armar()
  await manejar(creada("ses_h", { parentID: "ses_r" }))
  await manejar(inicia("ses_h"))
  await manejar(termina("ses_h"))
  assert.equal(envios.length, 0)
})

test("sesión desconocida: se consulta una vez a opencode y el resultado queda en caché", async () => {
  let consultas = 0
  const { manejar, envios } = armar({ obtener: async () => { consultas++; return { directorio: "C:\\get" } } })
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  assert.equal(consultas, 1)
  assert.equal(envios.length, 2)
  assert.equal(envios[0].payload.cwd, "C:\\get")
})

test("sesión desconocida que resulta ser subagente no avisa", async () => {
  const { manejar, envios } = armar({ obtener: async () => ({ directorio: "d", padre: "ses_r" }) })
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  assert.equal(envios.length, 0)
})

test("si la consulta de la sesión falla, el turno NO avisa (no se sabe si es subagente) pero permisos y preguntas sí, con la carpeta del plugin", async () => {
  const { manejar, envios } = armar({ obtener: async () => { throw new Error("sin red") } })
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  await manejar(inicia("ses_n")); await manejar(ev("session.execution.failed", { sessionID: "ses_n", error: { message: "x" } }))
  assert.equal(envios.length, 0)
  await manejar(ev("form.created", { form: { id: "f", sessionID: "ses_n", title: "Q", metadata: { kind: "question" }, fields: [] } }))
  assert.equal(envios.length, 1)
  assert.equal(envios[0].payload.cwd, "C:\\plugin")
})

test("un renamed de sesión desconocida no cuenta como información completa: el turno no avisa", async () => {
  const { manejar, envios } = armar({ obtener: async () => { throw new Error("sin red") } })
  await manejar(ev("session.renamed", { sessionID: "ses_n", title: "T" }))
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  assert.equal(envios.length, 0)
})

test("consulta que no trae carpeta tampoco es información completa para un turno", async () => {
  const { manejar, envios } = armar({ obtener: async () => ({}) })
  await manejar(inicia("ses_n")); await manejar(termina("ses_n"))
  assert.equal(envios.length, 0)
})

test("un fallo del turno avisa como error", async () => {
  const { manejar, envios } = armar()
  await manejar(creada("ses_r")); await manejar(inicia("ses_r"))
  await manejar(ev("session.execution.failed", { sessionID: "ses_r", error: { message: "límite" } }))
  assert.equal(envios[0].payload.evento, "error")
  assert.equal(envios[0].payload.resumen, "límite")
})

test("abortar (interrupted) no lanza nada", async () => {
  const { manejar, envios } = armar()
  await manejar(creada("ses_r")); await manejar(inicia("ses_r"))
  await manejar(ev("session.execution.interrupted", { sessionID: "ses_r", reason: "user" }))
  assert.equal(envios.length, 0)
})

test("una pregunta lanza el exe sin esperar", async () => {
  const { manejar, envios } = armar()
  await manejar(creada("ses_r"))
  await manejar(ev("form.created", { form: { id: "f", sessionID: "ses_r", title: "Q", metadata: { kind: "question" }, fields: [{ key: "q", description: "¿A o B?" }] } }))
  assert.equal(envios.length, 1)
  assert.equal(envios[0].esperar, false)
  assert.equal(envios[0].payload.pregunta, "¿A o B?")
})

test("form.created que no es pregunta no lanza el exe", async () => {
  const { manejar, envios } = armar()
  await manejar(creada("ses_r"))
  await manejar(ev("form.created", { form: { id: "f", sessionID: "ses_r", title: "Auth", metadata: { kind: "oauth" }, fields: [] } }))
  assert.equal(envios.length, 0)
})

test("un evento ignorado (delta de texto) no genera promesa: el manejador devuelve undefined", () => {
  const { manejar } = armar()
  assert.equal(manejar(ev("session.text.delta", { sessionID: "ses_r", delta: "a" })), undefined)
  assert.equal(manejar(null), undefined)
  assert.equal(manejar(ev("session.execution.started", { sessionID: "ses_r" })), undefined)
})

const pedido = (id = "per_1", s = "ses_r") => ev("permission.asked", { id, sessionID: s, action: "bash", resources: ["git push"] })

test("permiso: el exe dice allow, se responde `once` una sola vez", async () => {
  const { manejar, envios, respuestas } = armar()
  await manejar(creada("ses_r"))
  const p = manejar(pedido())
  await dejarCorrer()
  assert.equal(envios[0].esperar, true)
  assert.equal(envios[0].payload.herramienta, "bash")
  envios[0].hijo.salida = '{"decision":"allow"}\n'
  envios[0].hijo.emit("close", 0)
  await p
  assert.deepEqual(respuestas, [["ses_r", "per_1", "once"]])
})

test("permiso: el exe dice deny, se responde `reject`", async () => {
  const { manejar, envios, respuestas } = armar()
  const p = manejar(pedido("per_2"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"deny"}'
  envios[0].hijo.emit("close", 0)
  await p
  assert.deepEqual(respuestas, [["ses_r", "per_2", "reject"]])
})

test("permiso: el exe no imprime nada o imprime basura, no se responde (queda el prompt normal)", async () => {
  for (const salida of [undefined, "", "basura"]) {
    const { manejar, envios, respuestas } = armar()
    const p = manejar(pedido())
    await dejarCorrer()
    envios[0].hijo.salida = salida
    envios[0].hijo.emit("close", 0)
    await p
    assert.deepEqual(respuestas, [], String(salida))
  }
})

test("permiso: si la persona contesta en opencode primero, se cancela al exe y no se responde", async () => {
  const { manejar, envios, respuestas } = armar()
  const p = manejar(pedido("per_3"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"allow"}'
  await manejar(ev("permission.replied", { sessionID: "ses_r", requestID: "per_3", reply: "reject" }))
  await p
  assert.deepEqual(respuestas, [])
})

test("permiso: replied llega mientras se consulta la sesión => no se lanza el exe ni se responde", async () => {
  let liberar: (v: any) => void = () => {}
  const { manejar, envios, respuestas } = armar({ obtener: () => new Promise((r) => (liberar = r)) })
  const p = manejar(pedido("per_race"))
  await manejar(ev("permission.replied", { sessionID: "ses_r", requestID: "per_race", reply: "once" }))
  liberar({ directorio: "C:\\d" })
  await p
  assert.equal(envios.length, 0)
  assert.deepEqual(respuestas, [])
})

test("permiso: replied antes que asked tampoco lanza nada", async () => {
  const { manejar, envios } = armar()
  await manejar(ev("permission.replied", { sessionID: "ses_r", requestID: "per_pre", reply: "once" }))
  await manejar(pedido("per_pre"))
  assert.equal(envios.length, 0)
})

test("permiso: un asked re-entregado después de completarse no lanza ni responde otra vez", async () => {
  const { manejar, envios, respuestas } = armar()
  const p = manejar(pedido("per_dup"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"allow"}'
  envios[0].hijo.emit("close", 0)
  await p
  await manejar(pedido("per_dup"))
  assert.equal(envios.length, 1)
  assert.deepEqual(respuestas, [["ses_r", "per_dup", "once"]])
})

test("permiso: cancelarPendientes (reconexión) cancela al exe, no responde, y un asked re-entregado vuelve a lanzar", async () => {
  const { manejar, envios, respuestas } = armar()
  const p = manejar(pedido("per_rc"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"allow"}'
  manejar.cancelarPendientes()
  await p
  assert.deepEqual(respuestas, [])
  const p2 = manejar(pedido("per_rc"))
  await dejarCorrer()
  assert.equal(envios.length, 2)
  envios[1].hijo.emit("close", 0)
  await p2
})

test("permiso: cancelarPendientes mientras se consulta la sesión => no se lanza el exe", async () => {
  let liberar: (v: any) => void = () => {}
  const { manejar, envios } = armar({ obtener: () => new Promise((r) => (liberar = r)) })
  const p = manejar(pedido("per_x"))
  manejar.cancelarPendientes()
  liberar({ directorio: "d" })
  await p
  assert.equal(envios.length, 0)
})

test("una reconexión mientras se consulta la sesión no pierde avisos de pregunta ni de turno", async () => {
  for (const evento of [
    ev("form.created", { form: { id: "f", sessionID: "ses_q", title: "Q", metadata: { kind: "question" }, fields: [{ key: "q", description: "¿A o B?" }] } }),
    ev("session.execution.failed", { sessionID: "ses_q", error: { type: "x", message: "y" } }),
  ]) {
    let liberar: (v: any) => void = () => {}
    const { manejar, envios } = armar({ obtener: () => new Promise((r) => (liberar = r)) })
    const p = manejar(evento)
    manejar.cancelarPendientes()
    liberar({ directorio: "d" })
    await p
    assert.equal(envios.length, 1)
    assert.equal(envios[0].esperar, false)
  }
})

test("permiso: cerrar (abort del plugin) cancela pendientes, no responde y deja de aceptar permisos", async () => {
  const { manejar, envios, respuestas } = armar()
  const p = manejar(pedido("per_c1"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"allow"}'
  manejar.cerrar()
  await p
  await manejar(pedido("per_c2"))
  assert.equal(envios.length, 1)
  assert.deepEqual(respuestas, [])
})

test("permiso: un pedido repetido con el mismo id no lanza otro exe", async () => {
  const { manejar, envios } = armar()
  const p1 = manejar(pedido("per_4"))
  const p2 = manejar(pedido("per_4"))
  await dejarCorrer()
  assert.equal(envios.length, 1)
  envios[0].hijo.emit("close", 0)
  await Promise.all([p1, p2])
})

test("permiso: si responder falla (ya contestado) no tira y se reporta", async () => {
  const { manejar, envios, errores } = armar({ responder: async () => { throw new Error("already answered") } })
  const p = manejar(pedido("a"))
  await dejarCorrer()
  envios[0].hijo.salida = '{"decision":"deny"}'
  envios[0].hijo.emit("close", 0)
  await p
  assert.deepEqual(errores, ["responder"])
})

test("si no se puede lanzar el exe, el manejador no tira y reporta el error", async () => {
  const { manejar, errores } = armar({ falla: true })
  await manejar(creada("ses_r")); await manejar(inicia("ses_r"))
  await manejar(termina("ses_r"))
  assert.deepEqual(errores, ["enviar"])
})

test("eventos basura no tiran ni lanzan nada", async () => {
  const { manejar, envios, errores } = armar()
  for (const x of [null, undefined, 7, "x", {}, { type: "session.execution.succeeded" }, { type: "session.execution.succeeded", data: 4 }]) await manejar(x)
  assert.equal(envios.length, 0)
  assert.deepEqual(errores, [])
})

test("el plugin sin exe resoluble se apaga: no se suscribe a nada", async () => {
  const anterior = process.env.CLAUDE_NOTIF_EXE
  delete process.env.CLAUDE_NOTIF_EXE
  try {
    let suscripto = false
    const ctx = { location: { directory: "C:\\x" }, event: { subscribe: () => { suscripto = true; return (async function* () {})() } } }
    const limpiar = await (plugin as any).setup(ctx)
    assert.equal(suscripto, false)
    assert.equal(limpiar, undefined)
  } finally {
    if (anterior !== undefined) process.env.CLAUDE_NOTIF_EXE = anterior
  }
})

test("el plugin con exe se suscribe a los eventos y entrega la limpieza", async () => {
  const anterior = process.env.CLAUDE_NOTIF_EXE
  process.env.CLAUDE_NOTIF_EXE = process.execPath
  try {
    let opciones: any
    const ctx = { location: { directory: "C:\\x" }, event: { subscribe: (o: any) => { opciones = o; return (async function* () {})() } }, session: {}, permission: {} }
    const limpiar = await (plugin as any).setup(ctx)
    await dejarCorrer()
    assert.ok(opciones?.signal instanceof AbortSignal)
    assert.equal(typeof limpiar, "function")
    await limpiar()
    assert.equal(opciones.signal.aborted, true)
  } finally {
    if (anterior === undefined) delete process.env.CLAUDE_NOTIF_EXE
    else process.env.CLAUDE_NOTIF_EXE = anterior
  }
})
