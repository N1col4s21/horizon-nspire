//! horizon-nspire: baked model parts to and from a pack (horizon_core::pack),
//! so the calculator loads baked models instead of parsing and baking the
//! model JSON.
use crate::{
    bake::ModelQuad,
    blockstate::{Variant, bind::SelectedModels},
    model::{Direction, Material},
};
use horizon_core::pack::{PackError, Reader, Result, Writer};

/// The model's own `Direction`, by its place in `Direction::ALL`.
fn direction(w: &mut Writer, d: Direction) {
    w.u8(Direction::ALL.iter().position(|x| *x == d).unwrap() as u8);
}
fn read_direction(r: &mut Reader) -> Result<Direction> {
    let i = r.u8()?;
    Direction::ALL
        .get(i as usize)
        .copied()
        .ok_or_else(|| PackError(format!("bad direction {i}")))
}

impl ModelQuad {
    /// The quad without its material's sprite name, which only baking reads
    /// (the baked face keeps the sprite's layer).
    pub fn nspire_pack(&self, w: &mut Writer) {
        for p in self.positions.iter().flatten() {
            w.f32(*p);
        }
        for p in self.uv.iter().flatten() {
            w.f32(*p);
        }
        direction(w, self.facing);
        w.opt(self.cull, direction);
        w.bool(self.material.force_translucent);
        w.i32(self.tint_index);
        w.opt(self.shade_direction_override, direction);
        w.u8(self.light_emission);
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        let mut positions = [[0.0; 3]; 4];
        for p in positions.iter_mut().flatten() {
            *p = r.f32()?;
        }
        let mut uv = [[0.0; 2]; 4];
        for p in uv.iter_mut().flatten() {
            *p = r.f32()?;
        }
        Ok(Self {
            positions,
            uv,
            facing: read_direction(r)?,
            cull: r.opt(read_direction)?,
            material: Material {
                sprite: String::new(),
                force_translucent: r.bool()?,
            },
            tint_index: r.i32()?,
            shade_direction_override: r.opt(read_direction)?,
            light_emission: r.u8()?,
        })
    }
}

impl Variant {
    pub fn nspire_pack(&self, w: &mut Writer) {
        w.str(&self.model);
        self.rotations.iter().for_each(|t| w.u8(*t));
        w.bool(self.uv_lock);
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            model: r.str()?.to_owned(),
            rotations: [r.u8()?, r.u8()?, r.u8()?],
            uv_lock: r.bool()?,
        })
    }
}

impl SelectedModels {
    pub fn nspire_pack(&self, w: &mut Writer) {
        match self {
            Self::Variant(i) => {
                w.u8(0);
                w.len(*i);
            }
            Self::Multipart(parts) => {
                w.u8(1);
                w.seq(parts, |w, p| w.len(*p));
            }
        }
    }
    pub fn nspire_unpack(r: &mut Reader) -> Result<Self> {
        match r.u8()? {
            0 => Ok(Self::Variant(r.len()?)),
            1 => Ok(Self::Multipart(r.seq(|r| r.len())?)),
            b => Err(PackError(format!("bad model selection {b}"))),
        }
    }
}
