// claude-notif para opencode: traduce los eventos de opencode al JSON que entiende `claude-notif.exe hook`.
//
// Este plugin NO decide nada: no sabe de umbrales, do-not-disturb, cola ni teléfono. Eso vive en el exe (Rust).
// Solo reacciona a eventos que opencode ya emite (sin polling, sin timers en el camino normal, sin leer disco
// después de cargar) y lanza el exe únicamente para los cuatro avisos: terminado, error, permiso y pregunta.
//
// Contrato (ver rust/src/opencode.rs): por stdin una línea JSON
//   {"agente":"opencode","evento":"terminado"|"error"|"permiso"|"pregunta","sesion","cwd","pid"?,"titulo"?,
//    "resumen"?,"duracion_segundos"?,"herramienta"?,"accion"?,"pregunta"?}
// y, para un permiso, el exe puede imprimir {"decision":"allow"|"deny"}; el plugin responde en opencode.
//
// Eventos que usa (opencode 2.x, API de plugins V2; formas verificadas en 2.4.3):
//   session.created / session.renamed       directorio, padre (subagente) y título de la sesión
//   session.execution.started               arranca el reloj del turno
//   session.text.ended                      último texto del asistente (es el resumen: no hace falta pedirlo al SDK)
//   session.execution.succeeded / .failed   fin del turno; `interrupted` (el usuario abortó) no avisa y cierra el turno
//   permission.asked / permission.replied   permiso pedido / ya resuelto (lo respondió la persona en opencode)
//   form.created                            pregunta del agente (solo `metadata.kind === "question"`)
//
// Instalación: este archivo es el plugin entero (un solo .ts, solo módulos de node). `EXE` lo reemplaza el instalador;
// sin reemplazo se usa la variable CLAUDE_NOTIF_EXE; sin ninguno de los dos, el plugin queda apagado en silencio.
// Las funciones puras y el manejador se exportan para probarlos: `node --experimental-strip-types --test "opencode/*.test.ts"` (desde la raíz del repo).

import { spawn as spawnNode } from "node:child_process"
import { appendFileSync, existsSync, mkdirSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

const EXE = "__CLAUDE_NOTIF_EXE__"

// ───────────────────────────── lógica pura ─────────────────────────────

const MAX_ENTRADAS = 200
const MAX_TEXTO_GUARDADO = 2_000
const MAX_TEXTO_PAYLOAD = 1_000
const MAX_SALIDA_EXE = 4_096 // la decisión del exe es una línea corta: no se lee más que esto
const HERRAMIENTAS_DE_COMANDO = new Set(["bash"]) // sus recursos pueden ser un patrón (con * o ?), no el comando literal

export type InfoSesion = { directorio?: string; padre?: string; titulo?: string }

export type Estado = {
  inicios: Map<string, number>
  cerrados: Map<string, true> // turnos ya avisados (error y luego idle del mismo turno no avisan dos veces)
  textos: Map<string, string>
  sesiones: Map<string, InfoSesion>
}

export type Interpretacion =
  | { tipo: "turno"; sesion: string; duracion: number | undefined; texto: string; fallo: string | undefined }
  | { tipo: "permiso"; sesion: string; id: string; herramienta: string; accion: string }
  | { tipo: "pregunta"; sesion: string; texto: string }
  | { tipo: "permiso_resuelto"; id: string }

export type Payload = Record<string, string | number>

export function nuevoEstado(): Estado {
  return { inicios: new Map(), cerrados: new Map(), textos: new Map(), sesiones: new Map() }
}

/** Corta por unidades UTF-16 sin dejar medio par sustituto (un emoji partido rompería el JSON del exe). */
export function recortar(texto: string, max: number): string {
  if (texto.length <= max) return texto
  const corte = texto.slice(0, max)
  const ultimo = corte.charCodeAt(max - 1)
  return ultimo >= 0xd800 && ultimo <= 0xdbff ? corte.slice(0, -1) : corte
}

/** Un conjunto que no crece sin límite: al pasarse se descarta lo más viejo. */
function acotarConjunto(conjunto: Set<string>): void {
  while (conjunto.size > MAX_ENTRADAS) conjunto.delete(conjunto.values().next().value as string)
}

/** Los mapas del estado no crecen sin límite: al pasarse se descarta lo más viejo. */
function acotar<V>(mapa: Map<string, V>): void {
  while (mapa.size > MAX_ENTRADAS) mapa.delete(mapa.keys().next().value as string)
}

const esObjeto = (v: unknown): v is Record<string, any> => typeof v === "object" && v !== null
const texto = (v: unknown): string | undefined => (typeof v === "string" ? v : undefined)

/**
 * El efecto completo del permiso, o "" (sin acción: el exe no ofrece Permitir y la tarjeta cae al nombre de la herramienta).
 * Solo vale con UN recurso de texto y nada filtrado; en bash el recurso puede ser un patrón (* o ?), así que se prefiere
 * el comando literal de `metadata.command` y, sin él, un patrón no cuenta. Un texto de más de 1000 no se trunca: se omite.
 */
function accionCompleta(herramienta: string, d: Record<string, any>): string {
  let candidata: string | undefined
  if (HERRAMIENTAS_DE_COMANDO.has(herramienta.toLowerCase())) candidata = texto(d.metadata?.command)
  if (candidata === undefined) {
    const r = d.resources
    if (!Array.isArray(r) || r.length !== 1 || typeof r[0] !== "string") return ""
    candidata = r[0]
    if (HERRAMIENTAS_DE_COMANDO.has(herramienta.toLowerCase()) && /[*?]/.test(candidata)) return ""
  }
  return candidata.length > MAX_TEXTO_PAYLOAD ? "" : candidata
}

export function recordarSesion(estado: Estado, id: string, cambios: InfoSesion): void {
  const previa = estado.sesiones.get(id)
  estado.sesiones.delete(id) // se reinserta al final: la más reciente es la última en caer
  const definidos = Object.fromEntries(Object.entries(cambios).filter(([, v]) => v !== undefined))
  estado.sesiones.set(id, { ...previa, ...definidos })
  acotar(estado.sesiones)
}

function cerrarTurno(estado: Estado, sesion: string, ahoraMs: number) {
  const inicio = estado.inicios.get(sesion)
  const ultimo = estado.textos.get(sesion) ?? ""
  estado.inicios.delete(sesion)
  estado.textos.delete(sesion)
  const duracion = inicio === undefined ? undefined : Math.max(0, Math.floor((ahoraMs - inicio) / 1000))
  return { duracion, ultimo }
}

/**
 * Un evento de opencode -> lo que hay que hacer con él, o null. Va actualizando el estado (reloj del turno, último texto,
 * datos de sesión). Nunca tira: un evento raro se ignora.
 */
export function interpretar(estado: Estado, evento: unknown, ahoraMs: number): Interpretacion | null {
  if (!esObjeto(evento) || typeof evento.type !== "string" || !esObjeto(evento.data)) return null
  const d = evento.data
  const sesion = texto(d.sessionID)
  switch (evento.type) {
    case "session.created": {
      if (!sesion) return null
      recordarSesion(estado, sesion, { directorio: texto(d.location?.directory) ?? texto(evento.location?.directory), padre: texto(d.parentID), titulo: texto(d.title) })
      return null
    }
    case "session.renamed": {
      const titulo = texto(d.title)
      // solo una sesión ya conocida: un renamed suelto no es información completa (ni directorio ni padre)
      if (sesion && titulo !== undefined && estado.sesiones.has(sesion)) recordarSesion(estado, sesion, { titulo })
      return null
    }
    case "session.execution.started": {
      if (sesion) {
        estado.inicios.set(sesion, ahoraMs)
        estado.cerrados.delete(sesion)
        acotar(estado.inicios)
      }
      return null
    }
    case "session.text.ended": {
      const t = texto(d.text)
      if (sesion && t !== undefined) {
        estado.textos.set(sesion, recortar(t, MAX_TEXTO_GUARDADO))
        acotar(estado.textos)
      }
      return null
    }
    case "session.execution.interrupted": {
      if (sesion) {
        cerrarTurno(estado, sesion, ahoraMs)
        estado.cerrados.set(sesion, true) // un succeeded/failed tardío de este turno abortado no avisa
        acotar(estado.cerrados)
      }
      return null
    }
    case "session.execution.succeeded":
    case "session.execution.failed": {
      if (!sesion) return null
      const { duracion, ultimo } = cerrarTurno(estado, sesion, ahoraMs)
      if (estado.cerrados.has(sesion)) return null
      estado.cerrados.set(sesion, true)
      acotar(estado.cerrados)
      const fallo = evento.type === "session.execution.failed" ? (texto(d.error?.message) ?? "") : undefined
      return { tipo: "turno", sesion, duracion, texto: ultimo, fallo }
    }
    case "permission.asked": {
      const id = texto(d.id)
      if (!id || !sesion) return null
      const herramienta = texto(d.action) ?? ""
      return { tipo: "permiso", sesion, id, herramienta, accion: accionCompleta(herramienta, d) }
    }
    case "permission.replied": {
      const id = texto(d.requestID)
      return id ? { tipo: "permiso_resuelto", id } : null
    }
    case "form.created": {
      const form = d.form
      const sesionForm = esObjeto(form) ? texto(form.sessionID) : undefined
      if (!esObjeto(form) || !sesionForm || form.metadata?.kind !== "question") return null
      const campo = Array.isArray(form.fields) && esObjeto(form.fields[0]) ? form.fields[0] : {}
      return { tipo: "pregunta", sesion: sesionForm, texto: texto(campo.description) ?? texto(campo.title) ?? texto(form.title) ?? "" }
    }
    default:
      return null
  }
}

/** Interpretación + datos de la sesión -> JSON del contrato. null si no hay carpeta de trabajo (el exe lo descartaría). */
export function armarPayload(
  interp: Exclude<Interpretacion, { tipo: "permiso_resuelto" }>,
  info: InfoSesion,
  entorno: { pid: number | undefined; directorioPlugin: string },
): Payload | null {
  const cwd = info.directorio || entorno.directorioPlugin
  if (!cwd) return null
  const campos: Record<string, string | number | undefined> = { agente: "opencode", sesion: interp.sesion, cwd }
  // El título va en todos los eventos: el exe lo usa para enfocar la ventana "OC | <título>" del chat.
  campos.titulo = info.titulo
  if (entorno.pid !== undefined && Number.isInteger(entorno.pid) && entorno.pid > 0) campos.pid = entorno.pid
  switch (interp.tipo) {
    case "turno":
      campos.evento = interp.fallo === undefined ? "terminado" : "error"
      campos.resumen = (interp.fallo || interp.texto) && recortar(interp.fallo || interp.texto, MAX_TEXTO_PAYLOAD)
      campos.duracion_segundos = interp.duracion
      break
    case "permiso":
      campos.evento = "permiso"
      campos.herramienta = interp.herramienta
      campos.accion = interp.accion.length > MAX_TEXTO_PAYLOAD ? "" : interp.accion // nunca un efecto truncado
      break
    case "pregunta":
      campos.evento = "pregunta"
      campos.pregunta = recortar(interp.texto, MAX_TEXTO_PAYLOAD)
      break
  }
  const payload: Payload = {}
  for (const [k, v] of Object.entries(campos)) if (v !== undefined && v !== "") payload[k] = v
  return payload
}

// ───────────────────────────── pegamento con el sistema ─────────────────────────────

const PLAZO_PERMISO_MS = 345_000 // el exe espera hasta ~340 s la respuesta de la tarjeta

type Env = Record<string, string | undefined>
type Lanzar = (exe: string, args: string[], opciones: Record<string, unknown>) => any

/** El exe a usar: la constante que puso el instalador, o la variable CLAUDE_NOTIF_EXE; null si ninguna existe. */
export function resolverExe(constante: string, env: Env, existe: (ruta: string) => boolean): string | null {
  const candidatos = [constante.startsWith("__") ? "" : constante, env.CLAUDE_NOTIF_EXE ?? ""]
  return candidatos.find((ruta) => ruta !== "" && existe(ruta)) ?? null
}

/** Lo que el exe imprimió -> respuesta de opencode (`once`/`reject`); null si no decidió o no se entiende. */
export function leerDecision(salida: string): "once" | "reject" | null {
  const lineas = salida.split(/\r?\n/).map((l) => l.trim()).filter(Boolean).reverse()
  for (const linea of lineas) {
    try {
      const decision = JSON.parse(linea)?.decision
      if (decision === "allow") return "once"
      if (decision === "deny") return "reject"
    } catch {
      // línea que no es JSON: se sigue con la anterior
    }
  }
  return null
}

export type Envio = { resultado: Promise<string | null>; cancelar: () => void }

/**
 * Lanza `exe hook` y le escribe el payload por stdin. Sin `esperar` suelta el proceso y no mira su salida;
 * con `esperar` junta stdout hasta que cierra (null si falla, se cancela o vence el plazo). Nunca tira.
 */
export function enviarAExe(exe: string, payload: unknown, op: { esperar: boolean; timeoutMs: number; spawn: Lanzar }): Envio {
  let hijo: any
  let temporizador: ReturnType<typeof setTimeout> | undefined
  let resolver: (valor: string | null) => void = () => {}
  const resultado = new Promise<string | null>((res) => (resolver = res))
  const cerrar = (valor: string | null) => {
    clearTimeout(temporizador)
    resolver(valor)
  }
  const matar = () => {
    try {
      hijo?.kill()
    } catch {
      // ya había terminado
    }
  }
  try {
    hijo = op.spawn(exe, ["hook"], { windowsHide: true, stdio: ["pipe", op.esperar ? "pipe" : "ignore", "ignore"] })
    hijo.on("error", () => cerrar(null))
    hijo.stdin?.on("error", () => {})
    hijo.stdin.end(JSON.stringify(payload) + "\n")
    if (op.esperar) {
      let salida = ""
      hijo.stdout.setEncoding?.("utf8")
      const alLeer = (trozo: string) => {
        salida += trozo.length > MAX_SALIDA_EXE - salida.length ? trozo.slice(0, MAX_SALIDA_EXE - salida.length) : trozo
        if (salida.length >= MAX_SALIDA_EXE) {
          hijo.stdout.removeListener?.("data", alLeer) // más allá no se acumula nada; resume() vacía el pipe para no frenar al exe
          hijo.stdout.resume?.()
        }
      }
      hijo.stdout.on("data", alLeer)
      hijo.on("close", () => cerrar(salida))
      temporizador = setTimeout(() => {
        matar()
        cerrar(null)
      }, op.timeoutMs)
    } else {
      hijo.unref?.()
      cerrar(null)
    }
  } catch {
    cerrar(null)
  }
  return {
    resultado,
    cancelar: () => {
      matar()
      cerrar(null)
    },
  }
}

export type Manejador = {
  (evento: unknown): Promise<void> | undefined
  /** Reconexión del stream: cancela los exe pendientes y descarta lo que esté a medio lanzar. */
  cancelarPendientes: () => void
  /** Limpieza del plugin: cancela todo y no acepta más permisos. */
  cerrar: () => void
}

export type Dependencias = {
  pid: number | undefined
  directorioPlugin: string
  ahora: () => number
  obtenerSesion: (id: string) => Promise<InfoSesion>
  responder: (sesion: string, id: string, decision: "once" | "reject") => Promise<unknown>
  enviar: (payload: Payload, op: { esperar: boolean }) => Envio
  registrarError: (clase: string, error: unknown) => void
}

/**
 * El manejador de eventos: una función que opencode puede llamar sin esperar y que nunca tira. Interpreta el evento de
 * forma síncrona y solo devuelve una promesa cuando hay algo que hacer (los deltas de texto y demás ruido no cuestan nada).
 */
export function crearManejador(deps: Dependencias): Manejador {
  const estado = nuevoEstado()
  const pendientes = new Map<string, Envio>() // permisos esperando la decisión del exe
  const resueltos = new Set<string>() // permisos que la persona ya contestó en opencode (replied puede llegar antes que asked)
  const manejados = new Set<string>() // permisos ya atendidos: un asked re-entregado tras reconectar no repite nada
  let epoca = 0 // sube al cancelar: lo que empezó en una época anterior no lanza ni responde
  let cerrado = false

  async function infoDe(sesion: string): Promise<{ info: InfoSesion; completa: boolean }> {
    const guardada = estado.sesiones.get(sesion)
    if (guardada?.directorio) return { info: guardada, completa: true }
    try {
      recordarSesion(estado, sesion, await deps.obtenerSesion(sesion))
    } catch (error) {
      deps.registrarError("sesion", error)
    }
    const info = estado.sesiones.get(sesion) ?? {}
    return { info, completa: Boolean(info.directorio) }
  }

  const vigente = (id: string, desde: number) => !cerrado && desde === epoca && !resueltos.has(id)

  async function atenderPermiso(interp: Extract<Interpretacion, { tipo: "permiso" }>, payload: Payload, desde: number): Promise<void> {
    if (manejados.has(interp.id) || !vigente(interp.id, desde)) return
    manejados.add(interp.id)
    acotarConjunto(manejados)
    const envio = deps.enviar(payload, { esperar: true })
    pendientes.set(interp.id, envio)
    const decision = leerDecision((await envio.resultado) ?? "")
    if (pendientes.get(interp.id) === envio) pendientes.delete(interp.id)
    if (!decision || !vigente(interp.id, desde)) return
    try {
      await deps.responder(interp.sesion, interp.id, decision)
    } catch (error) {
      deps.registrarError("responder", error) // p.ej. la persona ya contestó en opencode
    }
  }

  async function atender(interp: Exclude<Interpretacion, { tipo: "permiso_resuelto" }>): Promise<void> {
    const desde = epoca
    try {
      if (interp.tipo === "permiso" && (manejados.has(interp.id) || !vigente(interp.id, desde))) return
      const { info, completa } = await infoDe(interp.sesion)
      // sin datos completos no se sabe si es un subagente: el aviso de turno se calla (permisos y preguntas sí avisan)
      if (interp.tipo === "turno" && (!completa || info.padre)) return
      // la época solo invalida permisos (su respuesta depende del stream); un aviso de turno o pregunta no se pierde
      if (cerrado || (interp.tipo === "permiso" && desde !== epoca)) return
      const payload = armarPayload(interp, info, { pid: deps.pid, directorioPlugin: deps.directorioPlugin })
      if (!payload) return
      if (interp.tipo === "permiso") await atenderPermiso(interp, payload, desde)
      else deps.enviar(payload, { esperar: false })
    } catch (error) {
      deps.registrarError("enviar", error)
    }
  }

  function cancelarPendientes() {
    epoca++
    for (const [id, envio] of pendientes) {
      manejados.delete(id) // nunca se respondió: si opencode lo vuelve a entregar, se atiende de nuevo
      envio.cancelar()
    }
    pendientes.clear()
  }

  const manejador = ((evento: unknown): Promise<void> | undefined => {
    let interp: Interpretacion | null
    try {
      interp = interpretar(estado, evento, deps.ahora())
    } catch (error) {
      deps.registrarError("manejar", error)
      return undefined
    }
    if (!interp) return undefined
    if (interp.tipo === "permiso_resuelto") {
      // síncrono: debe quedar anotado antes de que un asked en vuelo (esperando infoDe) llegue a lanzar el exe
      resueltos.add(interp.id)
      acotarConjunto(resueltos)
      const envio = pendientes.get(interp.id)
      pendientes.delete(interp.id)
      envio?.cancelar()
      return undefined
    }
    return atender(interp)
  }) as Manejador
  manejador.cancelarPendientes = cancelarPendientes
  manejador.cerrar = () => {
    cerrado = true
    cancelarPendientes()
  }
  return manejador
}

// ───────────────────────────── plugin de opencode ─────────────────────────────

const vistos = new Set<string>()

/** Una línea en %TEMP%\claude-notif\errores.log (como el exe), una sola vez por clase de error. Nunca tira. */
function registrarError(clase: string, error: unknown): void {
  if (vistos.has(clase)) return
  vistos.add(clase)
  try {
    const dir = join(tmpdir(), "claude-notif")
    mkdirSync(dir, { recursive: true })
    const ahora = new Date()
    const hora = `${String(ahora.getHours()).padStart(2, "0")}:${String(ahora.getMinutes()).padStart(2, "0")}`
    appendFileSync(join(dir, "errores.log"), `${hora} plugin-opencode ${clase}: ${(error as Error)?.message ?? error}\n`)
  } catch {
    // sin disco para el log: no hay nada más que hacer
  }
}

const REINTENTO_MIN_MS = 50
const REINTENTO_MAX_MS = 5_000

function esperar(ms: number, senal: AbortSignal): Promise<void> {
  return new Promise((resolver) => {
    if (senal.aborted) return resolver()
    const listo = () => {
      clearTimeout(temporizador)
      senal.removeEventListener("abort", listo)
      resolver()
    }
    const temporizador = setTimeout(listo, ms)
    senal.addEventListener("abort", listo, { once: true })
  })
}

/** opencode 2.x llama a `setup(ctx)`. Lo devuelto es la limpieza. */
async function setup(ctx: any): Promise<(() => Promise<void>) | undefined> {
  const exe = resolverExe(EXE, process.env, existsSync)
  if (!exe) return undefined
  const manejar = crearManejador({
    pid: process.pid,
    directorioPlugin: ctx?.location?.directory ?? "",
    ahora: Date.now,
    obtenerSesion: async (id) => {
      const s = await ctx.session.get({ sessionID: id })
      return { directorio: s?.location?.directory, padre: s?.parentID, titulo: s?.title }
    },
    responder: (sesion, id, decision) => ctx.permission.reply({ requestID: id, sessionID: sesion, decision }),
    enviar: (payload, op) => enviarAExe(exe, payload, { esperar: op.esperar, timeoutMs: PLAZO_PERMISO_MS, spawn: spawnNode }),
    registrarError,
  })

  const abortar = new AbortController()
  const escuchando = (async () => {
    let espera = REINTENTO_MIN_MS
    while (!abortar.signal.aborted) {
      try {
        for await (const evento of ctx.event.subscribe({ signal: abortar.signal })) {
          if (evento?.type !== "server.connected") espera = REINTENTO_MIN_MS
          void manejar(evento) // sin esperar (y sin promesa para lo que se ignora): un permiso pendiente no frena la lectura
        }
      } catch {
        // el stream se cae si el servidor reinicia: se reconecta
      }
      manejar.cancelarPendientes() // los permisos pendientes de la conexión anterior ya no se pueden responder con seguridad
      await esperar(espera, abortar.signal)
      espera = Math.min(espera * 2, REINTENTO_MAX_MS)
    }
  })()
  return async () => {
    abortar.abort()
    manejar.cerrar()
    await escuchando
  }
}

export default { id: "claude-notif", setup }
