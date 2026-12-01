// Refused: a collection cloned whole into a binding whose next use is
// `retain`, one function per collection.
#![allow(dead_code, unused_variables)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::BinaryHeap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;

// Refused: a slice copied, then retained.
fn copied_slice(shadowed: &[u32]) -> Vec<u32>
{
    let mut own = shadowed.to_vec();
    own.retain(|shadow| shadow % 2 == 0);
    own
}

// Refused: a vector cloned, then retained.
fn cloned_vector(values: &Vec<u32>) -> Vec<u32>
{
    let mut kept = values.clone();
    kept.retain(|value| *value > 3);
    kept
}

// Refused: a vector cloned, then retained through `retain_mut`.
fn cloned_vector_mut(values: &Vec<u32>) -> Vec<u32>
{
    let mut kept = values.clone();
    kept.retain_mut(|value| {
        *value += 1;
        *value > 3
    });
    kept
}

// Refused: a string copied, then retained.
fn owned_string(text: &str) -> String
{
    let mut letters = text.to_owned();
    letters.retain(|character| character.is_alphabetic());
    letters
}

// Refused: a deque cloned, then retained.
fn cloned_deque(values: &VecDeque<u32>) -> VecDeque<u32>
{
    let mut kept = values.clone();
    kept.retain(|value| *value > 3);
    kept
}

// Refused: a heap cloned, then retained.
fn cloned_heap(values: &BinaryHeap<u32>) -> BinaryHeap<u32>
{
    let mut kept = values.clone();
    kept.retain(|value| *value > 3);
    kept
}

// Refused: an ordered set cloned, then retained.
fn cloned_ordered_set(values: &BTreeSet<u32>) -> BTreeSet<u32>
{
    let mut kept = values.clone();
    kept.retain(|value| *value > 3);
    kept
}

// Refused: an ordered map cloned, then retained.
fn cloned_ordered_map(values: &BTreeMap<u32, String>) -> BTreeMap<u32, String>
{
    let mut kept = values.clone();
    kept.retain(|key, _| *key > 3);
    kept
}

// Refused: a hash set cloned, then retained.
fn cloned_hash_set(values: &HashSet<u32>) -> HashSet<u32>
{
    let mut kept = values.clone();
    kept.retain(|value| *value > 3);
    kept
}

// Refused: a hash map cloned, then retained, after a statement that does not
// use the binding.
fn cloned_hash_map(
    values: &HashMap<u32, String>,
    limit: u32,
) -> HashMap<u32, String>
{
    let mut kept = values.clone();
    let bound = limit.saturating_add(1);
    kept.retain(|key, _| *key > bound);
    kept
}

fn main()
{
}
