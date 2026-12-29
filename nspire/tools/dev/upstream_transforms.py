import sys
p = sys.argv[1]
s = open(p).read()
def rep(a, b):
    global s
    assert s.count(a) == 1, (a[:70], s.count(a))
    s = s.replace(a, b)
if 'nspire_unpack' not in s:
    rep('''    rotate: Vec<[u32; 3]>,
    mirror: Vec<[u32; 2]>,''', '''    // horizon-nspire: u16 ids (35 723 states), half the memory
    rotate: Vec<[u16; 3]>,
    mirror: Vec<[u16; 2]>,''')
    rep('''                let v = ids(v);
                [v[0], v[1], v[2]]''', '''                let v = ids(v);
                [v[0] as u16, v[1] as u16, v[2] as u16]''')
    rep('''                let v = ids(v);
                [v[0], v[1]]''', '''                let v = ids(v);
                [v[0] as u16, v[1] as u16]''')
    rep('''.map_or(state, |t| BlockStateId(t[r as usize - 1])),''', '''.map_or(state, |t| BlockStateId(u32::from(t[r as usize - 1]))),''')
    rep('''.map_or(state, |t| BlockStateId(t[m as usize - 1])),''', '''.map_or(state, |t| BlockStateId(u32::from(t[m as usize - 1]))),''')
    rep('''    pub fn entity_type(&self, state: BlockStateId) -> Option<&Arc<str>> {''', '''    /// horizon-nspire: the table as bytes (the calculator can't parse its
    /// 1.4 MB of JSON: the value tree alone is several times that).
    pub fn nspire_pack(&self, w: &mut horizon_core::pack::Writer) {
        w.len(self.rotate.len());
        for r in &self.rotate {
            r.iter().for_each(|&v| w.u16(v));
        }
        for m in &self.mirror {
            m.iter().for_each(|&v| w.u16(v));
        }
        for chunk in self.full.chunks(8) {
            w.u8(chunk.iter().enumerate().fold(0u8, |b, (i, &f)| b | (u8::from(f) << i)));
        }
        let loot: Vec<u32> = self.loot.iter().map(|s| s.0).collect();
        w.seq(&loot, |w, &v| w.u32(v));
        let mut by_type: std::collections::BTreeMap<&str, Vec<u32>> = std::collections::BTreeMap::new();
        for (s, t) in &self.entity_types {
            by_type.entry(t.as_ref()).or_default().push(s.0);
        }
        w.len(by_type.len());
        for (t, mut ids) in by_type {
            ids.sort_unstable();
            w.str(t);
            w.seq(&ids, |w, &v| w.u32(v));
        }
    }
    pub fn nspire_unpack(r: &mut horizon_core::pack::Reader<'_>) -> horizon_core::pack::Result<Self> {
        let n = r.len()?;
        let mut rotate = Vec::with_capacity(n);
        for _ in 0..n {
            rotate.push([r.u16()?, r.u16()?, r.u16()?]);
        }
        let mut mirror = Vec::with_capacity(n);
        for _ in 0..n {
            mirror.push([r.u16()?, r.u16()?]);
        }
        let mut full = Vec::with_capacity(n);
        for i in 0..n.div_ceil(8) {
            let b = r.u8()?;
            for k in 0..8 {
                if i * 8 + k < n {
                    full.push(b >> k & 1 != 0);
                }
            }
        }
        let mut loot = crate::state_set::StateSet::new();
        for _ in 0..r.len()? {
            loot.insert(BlockStateId(r.u32()?));
        }
        let mut entity_types = HashMap::new();
        for _ in 0..r.len()? {
            let t: Arc<str> = Arc::from(r.str()?.as_str());
            for _ in 0..r.len()? {
                entity_types.insert(BlockStateId(r.u32()?), t.clone());
            }
        }
        Ok(Self { rotate, mirror, full, loot, entity_types })
    }
    pub fn entity_type(&self, state: BlockStateId) -> Option<&Arc<str>> {''')
    open(p, 'w').write(s)
print('ok')
