//! Packs prepared 26.3 resources down to what terrain generation reads on the
//! calculator (`GeneratorData::load_terrain`), with the biome parameter
//! reports reduced ahead of time.
use std::{collections::BTreeMap, fs, path::Path};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

/// The worldgen bundles `load_terrain` reads.
const BUNDLES: &[&str] = &[
    "block_flags", "block_tags", "fluid_tags", "biomes", "biome_tags", "conditions", "carvers",
    "noises", "densities", "rules", "settings", "world_presets",
];

/// `src` is a prepared resources folder (holding facts.json and worldgen/).
/// With `tns`, every file gets ".tns" appended (the calculator's USB only
/// takes .tns files; the runtime finds "x.json" as "x.json.tns").
pub fn pack(src: &Path, dst: &Path, tns: bool) -> Result<u64, Error> {
    let suffix = if tns { ".tns" } else { "" };
    let mut total = 0u64;
    let mut put = |rel: &str, data: &[u8]| -> Result<(), Error> {
        let path = dst.join(format!("{rel}{suffix}"));
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, data)?;
        total += data.len() as u64;
        Ok(())
    };
    put("facts.json", &fs::read(src.join("facts.json"))?)?;
    for name in BUNDLES {
        put(&format!("worldgen/{name}.json"), &fs::read(src.join(format!("worldgen/{name}.json")))?)?;
    }
    let mut presets = BTreeMap::new();
    let reports = src.join("worldgen/biome_parameters");
    for entry in fs::read_dir(&reports)? {
        let path = entry?.path();
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("bad report name")?;
        let json = fs::read_to_string(&path)?;
        presets.insert(
            format!("minecraft:{stem}"),
            horizon_world::worldgen::generator::quantize_report_for_pack(&json)?,
        );
    }
    put("worldgen/presets.json", serde_json::to_string(&presets)?.as_bytes())?;
    Ok(total)
}
