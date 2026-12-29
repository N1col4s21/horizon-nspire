import sys
root = sys.argv[1]
p = root + '/horizon-client/src/advancements.rs'
s = open(p).read()
a = '''    /// Index the `recipe_unlocked` criteria by recipe: a grant that unlocks'''
if 'nspire_from_json' not in s:
    assert s.count(a) == 1
    s = s.replace(a, '''    /// horizon-nspire: the tree from one map of advancement id -> its JSON
    /// (the calculator can't walk the data folders).
    pub fn nspire_from_json(json: BTreeMap<String, Value>) -> Tree {
        let mut tree = Tree::default();
        for (id, v) in json {
            if let Some(a) = parse(&id, &v) {
                let index = tree.list.len();
                for (ci, c) in a.criteria.iter().enumerate() {
                    tree.by_trigger.entry(c.trigger.clone()).or_default().push((index, ci));
                }
                tree.by_id.insert(id, index);
                tree.list.push(a);
            }
        }
        tree.index_recipes();
        tree
    }
''' + a)
    open(p, 'w').write(s)
p = root + '/horizon-motion-core/src/lib.rs'
s = open(p).read()
if 'pub mod advancements;' not in s:
    s = s.replace('    pub mod nether_portal;\n}', '    pub mod nether_portal;\n    pub mod advancements;\n}', 1)
    s = s.replace('pub use upstream::{end_crystal,', 'pub use upstream::{advancements, end_crystal,', 1)
    open(p, 'w').write(s)
print('ok')
