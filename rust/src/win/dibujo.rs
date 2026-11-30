//! Dibujo de tarjetas: cada tarjeta se rasteriza UNA vez (Direct2D + DirectWrite) en una superficie de
//! DirectComposition. Moverla, hacerla aparecer o desaparecer lo hace el compositor (DWM) en la GPU.

use crate::animacion::muestras;
use crate::botones::{self, Boton};
use crate::aviso::{Aviso, Estado};
use crate::color::{self, GRIS_TARJETA, MONOGRAMAS, Rgb, TEXTO};
use crate::permiso;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{Interface, PCWSTR, Result, w};

// Medidas en DIP.
pub const ANCHO: f32 = 356.0;
pub const MARGEN: f32 = 24.0; // lugar para la sombra alrededor de la tarjeta
pub const RADIO: f32 = 10.0;
const RADIO_BOTON: f32 = 7.0;
pub const CERRAR: f32 = 22.0; // lado de la superficie del botón ✕
const TEXTO_X: f32 = 61.0;
const TEXTO_ANCHO: f32 = ANCHO - TEXTO_X - 14.0;
const LINEA: f32 = 18.0;
const MAX_LINEAS: u32 = 6;
const PUNTO: f32 = 4.0; // radio del punto de resultado
const PUNTO_HUECO: f32 = 2.0 * PUNTO + 6.0; // lo que corre el texto del estado

pub struct Grafica {
    pub dcomp: IDCompositionDesktopDevice,
    pub raiz: IDCompositionVisual2,
    _target: IDCompositionTarget,
    fabrica: ID2D1Factory1,
    dwrite: IDWriteFactory,
    familia: Vec<u16>,
    pub escala: f32,
}

/// Lo que queda de una tarjeta dibujada: sus superficies y su alto.
pub struct Dibujo {
    pub alto: f32,
    pub cuerpo: IDCompositionSurface,
    pub cerrar: IDCompositionSurface,
    /// false: la acción no se ve entera y la tarjeta solo ofrece Rechazar.
    pub permitir: bool,
    /// Realce de cada botón (Permitir, Rechazar) bajo el mouse; solo en una tarjeta con botones.
    pub realce_botones: Option<[IDCompositionSurface; 2]>,
}

fn color(c: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn redondeado(r: D2D_RECT_F, radio: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: radio, radiusY: radio }
}

fn traslacion(x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y }
}

impl Grafica {
    pub fn nueva(hwnd: HWND, escala: f32) -> Result<Self> {
        unsafe {
            let crear = |tipo: D3D_DRIVER_TYPE| {
                let mut d3d: Option<ID3D11Device> = None;
                D3D11CreateDevice(None, tipo, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None)
                    .map(|_| d3d)
            };
            // WARP (rasterizador de Windows): medido 17,5 MB privados contra 43,6 MB del driver de video.
            // Cada tarjeta se rasteriza una sola vez; las animaciones las hace DWM igual.
            let d3d = crear(D3D_DRIVER_TYPE_WARP).or_else(|_| crear(D3D_DRIVER_TYPE_HARDWARE))?.unwrap();
            let dxgi: IDXGIDevice = d3d.cast()?;
            let fabrica: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d = fabrica.CreateDevice(&dxgi)?;
            let dcomp: IDCompositionDesktopDevice = DCompositionCreateDevice3(&d2d)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let raiz = dcomp.CreateVisual()?;
            target.SetRoot(&raiz)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let familia = elegir_familia(&dwrite);
            Ok(Grafica { dcomp, raiz, _target: target, fabrica, dwrite, familia, escala })
        }
    }

    fn formato(&self, tam: f32, peso: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
        unsafe {
            let f = self.dwrite.CreateTextFormat(
                PCWSTR(self.familia.as_ptr()),
                None,
                peso,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                tam,
                w!("es-ar"),
            )?;
            f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, LINEA, LINEA * 0.78)?;
            Ok(f)
        }
    }

    fn texto(&self, s: &str, f: &IDWriteTextFormat, ancho: f32, alto: f32, una_linea: bool) -> Result<IDWriteTextLayout> {
        unsafe {
            let u: Vec<u16> = s.encode_utf16().collect();
            let l = self.dwrite.CreateTextLayout(&u, f, ancho, alto)?;
            if una_linea {
                l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            let signo = self.dwrite.CreateEllipsisTrimmingSign(f)?;
            let corte = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            l.SetTrimming(&corte, &signo)?;
            Ok(l)
        }
    }

    fn superficie(&self, ancho: f32, alto: f32) -> Result<IDCompositionSurface> {
        let px = |v: f32| (v * self.escala).ceil() as u32;
        unsafe { self.dcomp.CreateSurface(px(ancho), px(alto), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED) }
    }

    /// Abre la superficie para dibujar en DIP con el origen en (0,0) de la superficie.
    fn pintar(&self, s: &IDCompositionSurface, dibujar: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        unsafe {
            let mut desplazamiento = POINT::default();
            let dc: ID2D1DeviceContext = s.BeginDraw(None, &mut desplazamiento)?;
            dc.SetDpi(96.0 * self.escala, 96.0 * self.escala);
            dc.SetTransform(&traslacion(desplazamiento.x as f32 / self.escala, desplazamiento.y as f32 / self.escala));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let r = dibujar(&dc);
            s.EndDraw()?;
            r
        }
    }

    pub fn dibujar(&self, aviso: &Aviso, enfasis: Rgb) -> Result<Dibujo> {
        let espera = aviso.estado != Estado::Termino;
        let fondo = if espera { color::fondo_espera(enfasis) } else { GRIS_TARJETA };
        let (c_fondo, c_borde, c_secundario, c_hora) = if espera {
            let sec = color::texto_secundario(fondo);
            (color(fondo, 1.0), color(color::mezclar(enfasis, GRIS_TARJETA, 0.55), 1.0), color(sec, 1.0), color(sec, 0.8))
        } else {
            (color(GRIS_TARJETA, 0.95), color(Rgb(255, 255, 255), 0.09), color(Rgb(0xEB, 0xEB, 0xF5), 0.62), color(Rgb(0xEB, 0xEB, 0xF5), 0.38))
        };
        let estado_txt = if aviso.worktree.is_empty() { aviso.texto_estado() } else { format!("{} · {}", aviso.texto_estado(), aviso.worktree) };

        let f_titulo = self.formato(13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        let f_estado = self.formato(13.0, DWRITE_FONT_WEIGHT_MEDIUM)?;
        let f_cuerpo = self.formato(13.0, DWRITE_FONT_WEIGHT_NORMAL)?;
        let f_hora = self.formato(12.0, DWRITE_FONT_WEIGHT_NORMAL)?;

        unsafe {
            let hora = self.texto(&aviso.hora, &f_hora, 80.0, LINEA, true)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            hora.GetMetrics(&mut m)?;
            let ancho_hora = m.widthIncludingTrailingWhitespace;
            let proyecto = self.texto(&aviso.proyecto, &f_titulo, TEXTO_ANCHO - ancho_hora - 8.0, LINEA, true)?;
            let corrimiento = if aviso.resultado.is_some() { PUNTO_HUECO } else { 0.0 };
            let estado = self.texto(&estado_txt, &f_estado, TEXTO_ANCHO - corrimiento, LINEA, true)?;
            let resumen = self.texto(&aviso.resumen, &f_cuerpo, TEXTO_ANCHO, LINEA * MAX_LINEAS as f32, false)?;
            resumen.GetMetrics(&mut m)?;
            let alto_resumen = if aviso.resumen.is_empty() { 0.0 } else { (m.lineCount.min(MAX_LINEAS) as f32) * LINEA };

            let y_resumen = 12.0 + LINEA + 1.0 + LINEA + 1.0;
            let y_fin = (y_resumen + alto_resumen).max(12.0 + 38.0);
            let con_botones = aviso.pedido.is_some_and(|p| p.botones);
            // m.height cubre el texto entero aunque la tarjeta lo recorte a MAX_LINEAS.
            let lineas = m.lineCount.max((m.height / LINEA).ceil() as u32);
            let permitir = con_botones && permiso::permitir_visible(aviso.pedido.is_some_and(|p| p.completa), lineas, MAX_LINEAS);
            let y_botones = if con_botones && !permitir { y_fin + LINEA } else { y_fin };
            let alto = if con_botones { botones::alto_con_botones(y_botones) } else { y_fin + 13.0 };

            let cuerpo = self.superficie(ANCHO + 2.0 * MARGEN, alto + 2.0 * MARGEN)?;
            self.pintar(&cuerpo, |dc| {
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                let caja = redondeado(rect(MARGEN, MARGEN, ANCHO, alto), RADIO);

                // Sombra: la forma de la tarjeta, desenfocada por el efecto Shadow de Direct2D.
                let lista = dc.CreateCommandList()?;
                let destino = dc.GetTarget()?;
                dc.SetTarget(&lista);
                dc.SetTransform(&traslacion(0.0, 0.0));
                let negro = dc.CreateSolidColorBrush(&color(Rgb(0, 0, 0), 1.0), None)?;
                dc.FillRoundedRectangle(&caja, &negro);
                lista.Close()?;
                dc.SetTarget(&destino);
                dc.SetTransform(&base);
                let sombra = dc.CreateEffect(&CLSID_D2D1Shadow)?;
                sombra.SetInput(0, &lista, true);
                sombra.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &10.0f32.to_le_bytes())?;
                let c = [0.0f32, 0.0, 0.0, 0.38];
                let bytes: Vec<u8> = c.iter().flat_map(|v| v.to_le_bytes()).collect();
                sombra.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &bytes)?;
                dc.DrawImage(&sombra.GetOutput()?, Some(&D2D_POINT_2F { x: 0.0, y: 10.0 }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);

                let pincel = |c: D2D1_COLOR_F| dc.CreateSolidColorBrush(&c, None);
                dc.FillRoundedRectangle(&caja, &pincel(c_fondo)?);
                dc.DrawRoundedRectangle(&redondeado(rect(MARGEN + 0.5, MARGEN + 0.5, ANCHO - 1.0, alto - 1.0), RADIO - 0.5), &pincel(c_borde)?, 1.0, None);

                // Ícono: squircle con degradé fijo por proyecto e iniciales.
                let (claro, oscuro) = MONOGRAMAS[color::monograma(&aviso.proyecto, enfasis)];
                let paradas = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: color(claro, 1.0) },
                    D2D1_GRADIENT_STOP { position: 1.0, color: color(oscuro, 1.0) },
                ];
                let rt: &ID2D1RenderTarget = dc;
                let coleccion = rt.CreateGradientStopCollection(&paradas, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                let (ix, iy) = (MARGEN + 12.0, MARGEN + 12.0);
                let degrade = dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: D2D_POINT_2F { x: ix + 8.0, y: iy }, endPoint: D2D_POINT_2F { x: ix + 30.0, y: iy + 38.0 } },
                    None,
                    &coleccion,
                )?;
                let icono = redondeado(rect(ix, iy, 38.0, 38.0), 9.0);
                dc.FillRoundedRectangle(&icono, &degrade);
                if espera {
                    dc.DrawRoundedRectangle(&icono, &pincel(color(Rgb(0, 0, 0), 0.15))?, 1.0, None);
                }
                let f_ini = self.formato(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
                f_ini.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f_ini.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let ini = self.texto(&aviso.iniciales, &f_ini, 38.0, 38.0, true)?;
                dc.DrawTextLayout(D2D_POINT_2F { x: ix, y: iy }, &ini, &pincel(color(Rgb(255, 255, 255), 1.0))?, D2D1_DRAW_TEXT_OPTIONS_NONE);

                let tx = MARGEN + TEXTO_X;
                let principal = pincel(color(TEXTO, 1.0))?;
                dc.DrawTextLayout(D2D_POINT_2F { x: tx, y: MARGEN + 12.0 }, &proyecto, &principal, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                dc.DrawTextLayout(D2D_POINT_2F { x: tx + TEXTO_ANCHO - ancho_hora, y: MARGEN + 12.5 }, &hora, &pincel(c_hora)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
                if let Some(r) = aviso.resultado {
                    let centro = D2D_POINT_2F { x: tx + PUNTO, y: MARGEN + 12.0 + LINEA + 1.0 + LINEA / 2.0 };
                    dc.FillEllipse(&D2D1_ELLIPSE { point: centro, radiusX: PUNTO, radiusY: PUNTO }, &pincel(color(color::resultado(r), 1.0))?);
                }
                dc.DrawTextLayout(D2D_POINT_2F { x: tx + corrimiento, y: MARGEN + 12.0 + LINEA + 1.0 }, &estado, &principal, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                if alto_resumen > 0.0 {
                    dc.DrawTextLayout(D2D_POINT_2F { x: tx, y: MARGEN + y_resumen }, &resumen, &pincel(c_secundario)?, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                if con_botones && !permitir {
                    let aviso_largo = self.texto(botones::AVISO_NO_COMPLETA, &f_cuerpo, TEXTO_ANCHO, LINEA, true)?;
                    dc.DrawTextLayout(D2D_POINT_2F { x: tx, y: MARGEN + y_fin }, &aviso_largo, &principal, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                }
                if con_botones {
                    let f_boton = self.formato(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
                    f_boton.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                    f_boton.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    let y = MARGEN + botones::y_fila(alto);
                    for b in Boton::AMBOS.into_iter().filter(|b| permitir || *b != Boton::Permitir) {
                        let x = MARGEN + b.x();
                        let (relleno, letra) = match b {
                            Boton::Permitir => (color(Rgb(255, 255, 255), 0.94), color(Rgb(0x1C, 0x1C, 0x1E), 1.0)),
                            Boton::Rechazar => (color(Rgb(0, 0, 0), 0.26), color(TEXTO, 1.0)),
                        };
                        dc.FillRoundedRectangle(&redondeado(rect(x, y, botones::ANCHO, botones::ALTO), RADIO_BOTON), &pincel(relleno)?);
                        if b == Boton::Rechazar {
                            let borde = redondeado(rect(x + 0.5, y + 0.5, botones::ANCHO - 1.0, botones::ALTO - 1.0), RADIO_BOTON - 0.5);
                            dc.DrawRoundedRectangle(&borde, &pincel(color(Rgb(255, 255, 255), 0.18))?, 1.0, None);
                        }
                        let rotulo = self.texto(b.texto(), &f_boton, botones::ANCHO, botones::ALTO, true)?;
                        dc.DrawTextLayout(D2D_POINT_2F { x, y }, &rotulo, &pincel(letra)?, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                    }
                }

                Ok(())
            })?;

            let cerrar = self.superficie(CERRAR, CERRAR)?;
            self.pintar(&cerrar, |dc| {
                let centro = D2D_POINT_2F { x: CERRAR / 2.0, y: CERRAR / 2.0 };
                let circulo = D2D1_ELLIPSE { point: centro, radiusX: 10.0, radiusY: 10.0 };
                dc.FillEllipse(&circulo, &dc.CreateSolidColorBrush(&color(Rgb(0x3C, 0x3C, 0x40), 0.96), None)?);
                dc.DrawEllipse(&circulo, &dc.CreateSolidColorBrush(&color(Rgb(255, 255, 255), 0.16), None)?, 1.0, None);
                let trazo = self.fabrica.CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() },
                    None,
                )?;
                let x = dc.CreateSolidColorBrush(&color(Rgb(0xE0, 0xE0, 0xE0), 1.0), None)?;
                let d = 3.5;
                dc.DrawLine(D2D_POINT_2F { x: centro.x - d, y: centro.y - d }, D2D_POINT_2F { x: centro.x + d, y: centro.y + d }, &x, 1.4, &trazo);
                dc.DrawLine(D2D_POINT_2F { x: centro.x + d, y: centro.y - d }, D2D_POINT_2F { x: centro.x - d, y: centro.y + d }, &x, 1.4, &trazo);
                Ok(())
            })?;

            let realce_botones = if con_botones { Some([self.realce(Rgb(0, 0, 0), 0.12)?, self.realce(Rgb(255, 255, 255), 0.16)?]) } else { None };
            Ok(Dibujo { alto, cuerpo, cerrar, permitir, realce_botones })
        }
    }

    /// Capa translúcida del tamaño de un botón: se pone encima cuando el mouse lo señala.
    fn realce(&self, c: Rgb, opacidad: f32) -> Result<IDCompositionSurface> {
        let s = self.superficie(botones::ANCHO, botones::ALTO)?;
        self.pintar(&s, |dc| unsafe {
            let forma = redondeado(rect(0.0, 0.0, botones::ANCHO, botones::ALTO), RADIO_BOTON);
            dc.FillRoundedRectangle(&forma, &dc.CreateSolidColorBrush(&color(c, opacidad), None)?);
            Ok(())
        })?;
        Ok(s)
    }

    /// Animación de DirectComposition: la curva muestreada en tramos; la corre el compositor, no nosotros.
    pub fn animacion(&self, desde: f32, hasta: f32, ms: u32, curva: fn(f64) -> f64) -> Result<IDCompositionAnimation> {
        const TRAMOS: usize = 24;
        unsafe {
            let a = self.dcomp.CreateAnimation()?;
            let v = muestras(desde as f64, hasta as f64, TRAMOS, curva);
            let dur = ms as f64 / 1000.0;
            let paso = dur / TRAMOS as f64;
            for i in 0..TRAMOS {
                a.AddCubic(paso * i as f64, v[i] as f32, ((v[i + 1] - v[i]) / paso) as f32, 0.0, 0.0)?;
            }
            a.End(dur, hasta)?;
            Ok(a)
        }
    }
}

fn elegir_familia(dwrite: &IDWriteFactory) -> Vec<u16> {
    let preferida = "Segoe UI Variable Text";
    let nombre = super::ancho(preferida);
    let existe = unsafe {
        let mut coleccion = None;
        dwrite.GetSystemFontCollection(&mut coleccion, false).is_ok()
            && coleccion.is_some_and(|c| {
                let (mut indice, mut hay) = (0u32, Default::default());
                c.FindFamilyName(PCWSTR(nombre.as_ptr()), &mut indice, &mut hay).is_ok() && hay == true
            })
    };
    super::ancho(if existe { preferida } else { "Segoe UI" })
}
