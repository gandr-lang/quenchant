//! Process statics that hold computed results across runs.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::RwLock;
use std::sync::atomic::AtomicU32;

/// A memo the consumer defines: a map of results.
struct Memo
{
    entries: BTreeMap<String, u32>,
}

impl Memo
{
    const fn empty() -> Self
    {
        Self {
            entries: BTreeMap::new(),
        }
    }
}

/// A built grammar: a process fact that owns its tables.
struct Grammar
{
    rules: Vec<u32>,
}

// A collection behind each cell kind: refused.

static STRATA: OnceLock<BTreeMap<u32, String>> = OnceLock::new();

static SHARED: OnceLock<Arc<BTreeMap<u32, String>>> = OnceLock::new();

static CATALOGUES: LazyLock<HashMap<u32, String>> = LazyLock::new(HashMap::new);

static CLOSURE_HEADS: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

static SEEN: RwLock<BTreeSet<u32>> = RwLock::new(BTreeSet::new());

static LOWERINGS: Mutex<Memo> = Mutex::new(Memo::empty());

static SLOTS: [OnceLock<u32>; 4] = [const { OnceLock::new() }; 4];

// A process fact, a counter and a table of constants: accepted.

static PBG: OnceLock<Grammar> = OnceLock::new();

static BUILD: LazyLock<String> = LazyLock::new(String::new);

static TAKEN: AtomicU32 = AtomicU32::new(0);

static NAMES: &[&str] = &["one", "two"];

// The store states the root it fronts: accepted.

#[expect(result_static_needs_a_home, reason = "fronts the store")]
static INSTALLED: OnceLock<Mutex<Memo>> = OnceLock::new();

// An exception the site does not state: refused at the crate root.

#[expect(result_static_needs_a_home)]
static UNREASONED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

#[expect(result_static_needs_a_home, reason = "a cache")]
static ROOTLESS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

#[expect(
    result_static_needs_a_home,
    reason = "a module's expectation excepts nothing inside it"
)]
mod inherited
{
    pub static READINGS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
}

#[allow(result_static_needs_a_home)]
static ALLOWED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

#[cfg(test)]
mod tests
{
    static RACED: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
}

fn main()
{
    let _ = (
        &STRATA,
        &SHARED,
        &CATALOGUES,
        &CLOSURE_HEADS,
        &SEEN,
        &LOWERINGS,
        &SLOTS,
    );
    let _ = (
        &PBG,
        &BUILD,
        &TAKEN,
        NAMES,
        &INSTALLED,
        &UNREASONED,
        &ROOTLESS,
        &ALLOWED,
    );
    let _ = &inherited::READINGS;
    let _ = PBG.get().map(|grammar| grammar.rules.len());
}
