//! Triangle inputs for a rasterizer without native barycentrics. A geometry
//! stage supplies ordinary interpolants for the weights, and flat copies of
//! only the corner values a pixel shader reads.

use super::bitcode::{Attr, Term, V};
use super::container::SigElement;
use super::shader::{Geometry, Shader};
use crate::ShaderError;
use crate::dxbc::{Container, FourCC};

const WEIGHTS: &str = "VICTORYWEIGHTS";
const CORNER: &str = "VICTORYCORNER";
const REGISTERS: u32 = 32;

thread_local! {
    static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Emit a pixel shader with additional ordinary triangle inputs instead of
/// using the rasterizer's optional barycentric operations.
pub fn with_triangle_inputs<R>(emit: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENABLED.set(self.0);
        }
    }
    let _restore = Restore(ENABLED.replace(true));
    emit()
}

pub(super) fn enabled() -> bool {
    ENABLED.get()
}

/// Whether the translator's DXIL declares the optional Barycentrics feature.
pub fn needs_barycentrics(dxil: &[u8]) -> bool {
    Container::parse(dxil).ok().is_some_and(|c| {
        c.part(FourCC::SFI0)
            .and_then(|p| p.data.first_chunk::<8>())
            .is_some_and(|bits| u64::from_le_bytes(*bits) & 0x2_0000 != 0)
    })
}

fn extra_input(
    inputs: &mut Vec<SigElement>,
    name: &str,
    index: u32,
    interp: u8,
    comp: u8,
    cols: u8,
) -> Result<usize, &'static str> {
    if let Some(id) = inputs
        .iter()
        .position(|e| e.name == name && e.index == index)
    {
        return Ok(id);
    }
    let first = inputs
        .iter()
        .filter(|e| e.name != WEIGHTS && e.name != CORNER)
        .filter_map(|e| e.row)
        .max()
        .map_or(0, |row| row + 1);
    let (row, col) = (first..REGISTERS)
        .find_map(|row| {
            let mut used = 0u8;
            for e in inputs.iter().filter(|e| e.row == Some(row)) {
                if e.interp != interp {
                    return None;
                }
                used |= ((1 << e.cols) - 1) << e.col;
            }
            (0..=4 - cols)
                .find(|&col| used & (((1 << cols) - 1) << col) == 0)
                .map(|col| (row, col))
        })
        .ok_or("triangle inputs exceed the pixel shader's signature")?;
    let id = inputs.len();
    inputs.push(SigElement {
        name: name.into(),
        index,
        kind: 0,
        comp,
        interp,
        row: Some(row),
        col,
        cols,
        usage: 0,
        half: false,
    });
    Ok(id)
}

pub(super) fn weights(inputs: &mut Vec<SigElement>, mode: u8) -> Result<usize, &'static str> {
    extra_input(inputs, WEIGHTS, u32::from(mode), mode, 9, 2)
}

pub(super) fn corner(
    inputs: &mut Vec<SigElement>,
    id: usize,
    col: u8,
    vertex: u8,
) -> Result<usize, &'static str> {
    let e = &inputs[id];
    let row = e
        .row
        .ok_or("a corner value without a pixel input register")?;
    if e.kind != 0 || !matches!(e.comp, 4 | 5 | 9) {
        return Err("a corner value of a system input or unsupported type");
    }
    let channel = row * 4 + u32::from(e.col + col);
    let index = channel * 2 + u32::from(vertex - 1);
    extra_input(inputs, CORNER, index, 1, e.comp, 1)
}

fn sig(dxil: &[u8], part: FourCC) -> Result<Vec<SigElement>, ShaderError> {
    let c = Container::parse(dxil)?;
    c.part(part)
        .map_or_else(|| Ok(Vec::new()), |p| super::signature(p.data))
}

/// The geometry stage for a VS and a PS emitted with [`with_triangle_inputs`].
/// An ordinary PS needs no additional stage.
pub fn triangle_inputs_gs(vs: &[u8], ps: &[u8]) -> Result<Option<Vec<u8>>, ShaderError> {
    let ps = sig(ps, FourCC::ISG1)?;
    if !ps.iter().any(|e| e.name == WEIGHTS || e.name == CORNER) {
        return Ok(None);
    }
    let mut inputs = sig(vs, FourCC::OSG1)?;
    if let Some(psv) = Container::parse(vs)?.part(FourCC::PSV0) {
        super::vertex_output_interpolation(psv.data, &mut inputs)?;
    }
    build(inputs, &ps).map(Some)
}

#[cfg(all(windows, any(test, feature = "host")))]
pub(super) fn generated(e: &SigElement) -> bool {
    e.name == WEIGHTS || e.name == CORNER
}

#[derive(Clone, Copy)]
enum Source {
    Vertex(usize),
    Weights,
    Corner { input: usize, col: u8, vertex: u32 },
    Primitive,
}

fn build(mut inputs: Vec<SigElement>, ps: &[SigElement]) -> Result<Vec<u8>, ShaderError> {
    let unsupported = |what| ShaderError::Unsupported { offset: 0, what };
    if inputs.iter().any(|e| e.row.is_none())
        || !inputs
            .iter()
            .any(|e| e.kind == 3 && e.comp == 9 && e.cols == 4)
    {
        return Err(unsupported(
            "triangle inputs without a packed vertex signature and position",
        ));
    }
    for e in &mut inputs {
        e.usage = (1 << e.cols) - 1;
    }
    let mut outputs = inputs.clone();
    let mut sources: Vec<_> = (0..inputs.len()).map(Source::Vertex).collect();
    for e in ps {
        let (source, interp) = match e.name.as_str() {
            WEIGHTS if (2..=7).contains(&e.index) && e.comp == 9 && e.cols == 2 => {
                (Source::Weights, e.index as u8)
            }
            CORNER if e.cols == 1 => {
                let (row, col) = (e.index / 8, (e.index / 2 % 4) as u8);
                let base = ps
                    .iter()
                    .find(|p| {
                        p.kind == 0
                            && p.name != WEIGHTS
                            && p.name != CORNER
                            && p.row == Some(row)
                            && (p.col..p.col + p.cols).contains(&col)
                    })
                    .ok_or_else(|| unsupported("a triangle corner with no source pixel input"))?;
                let col = col - base.col;
                let input = inputs
                    .iter()
                    .position(|v| {
                        v.name.eq_ignore_ascii_case(&base.name)
                            && v.index == base.index
                            && v.kind == 0
                            && v.comp == e.comp
                            && col < v.cols
                    })
                    .ok_or_else(|| {
                        unsupported("a triangle corner with no matching vertex output")
                    })?;
                (
                    Source::Corner {
                        input,
                        col,
                        vertex: e.index % 2 + 1,
                    },
                    1,
                )
            }
            WEIGHTS | CORNER => return Err(unsupported("an invalid triangle input")),
            _ if e.kind == 10 => (Source::Primitive, 1),
            _ => continue,
        };
        if e.row.is_none()
            || outputs.iter().any(|o| {
                o.row == e.row
                    && (o.interp != interp || (o.col < e.col + e.cols && e.col < o.col + o.cols))
            })
        {
            return Err(unsupported(
                "a triangle input overlaps a geometry output register",
            ));
        }
        outputs.push(SigElement {
            interp,
            usage: (1 << e.cols) - 1,
            ..e.clone()
        });
        sources.push(source);
    }
    let mut s = Shader::new(false);
    s.geometry = Some(Geometry { max_vertices: 3 });
    s.inputs = inputs;
    s.outputs = outputs;
    let b = s.entry;
    let mut corners: Vec<Option<V>> = vec![None; sources.len()];
    for (id, source) in sources.iter().enumerate() {
        corners[id] = match *source {
            Source::Corner { input, col, vertex } => {
                Some(super::rect::load(&mut s, input, col, vertex))
            }
            Source::Primitive => {
                Some(s.op(b, "primitiveID.i32", Attr::ReadNone, s.t.i32, 108, &[]))
            }
            _ => None,
        };
    }
    let stream = s.m.i8(0);
    for vertex in 0..3 {
        for (id, source) in sources.iter().enumerate() {
            let op = if s.outputs[id].comp == 9 {
                "storeOutput.f32"
            } else {
                "storeOutput.i32"
            };
            for col in 0..s.outputs[id].cols {
                let value = match *source {
                    Source::Vertex(input) => super::rect::load(&mut s, input, col, vertex),
                    Source::Weights => s.m.f32(if vertex == u32::from(col) + 1 {
                        1.0f32.to_bits()
                    } else {
                        0
                    }),
                    _ => corners[id].unwrap(),
                };
                let args = [s.m.i32(id as u32), s.m.i32(0), s.m.i8(col), value];
                s.op(b, op, Attr::NoUnwind, s.t.void, 5, &args);
            }
        }
        s.op(b, "emitStream", Attr::NoUnwind, s.t.void, 97, &[stream]);
    }
    s.m.terminate(b, Term::Ret);
    Ok(s.finish())
}
