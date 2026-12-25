/// One cell of a frame: a brightness (the index in the 16-glyph ramp ` .'`:-~=+*oxX#%@`) and the layer (false = the head, true = the accent cells).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cell { pub glyph: u8, pub accent: bool }
impl Cell { pub const EMPTY: Cell = Cell { glyph: 0, accent: false }; }

/// The grid the kernel returns: `rows` of `cols` cells.
pub struct Frame { pub cols: usize, pub rows: usize, pub cells: Vec<Cell> }
impl Frame { pub fn cell(&self, j: usize, i: usize) -> Cell { self.cells[j * self.cols + i] } }

/// The expression: eyes 0..1, look -1..1, lookv -1 (up)..1 (down), browr -1..1, brows -1 (angry)..1 (worried), curve -1 (frown)..1 (smile), mopen 0..1, cross 0..1 (both pupils toward the nose).
#[derive(Clone, Copy, Debug)]
pub struct Pose { pub eyes: f64, pub look: f64, pub lookv: f64, pub browr: f64, pub brows: f64, pub curve: f64, pub mopen: f64, pub cross: f64 }
