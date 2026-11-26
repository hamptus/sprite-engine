use sprite_core::selection::{SelectionMask, SelectionMode};

/// Small deterministic generator so the tests need no dependencies.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
}

fn random_mask(rng: &mut Lcg, w: u32, h: u32, density: u32) -> SelectionMask {
    let mut m = SelectionMask::new(w, h);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            if rng.next() % 100 < density {
                m.set(x, y, true);
            }
        }
    }
    m
}

/// The original iterative 4-neighbor grow, one ring per step.
fn naive_expand(m: &SelectionMask, radius: u32) -> SelectionMask {
    let mut cur = m.clone();
    for _ in 0..radius {
        let prev = cur.clone();
        for y in 0..m.height() as i32 {
            for x in 0..m.width() as i32 {
                if !prev.contains(x, y)
                    && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&(a, b)| prev.contains(a, b))
                {
                    cur.set(x, y, true);
                }
            }
        }
    }
    cur
}

/// The original iterative shrink: a pixel goes when any 4-neighbor is unselected or off the mask.
fn naive_contract(m: &SelectionMask, radius: u32) -> SelectionMask {
    let mut cur = m.clone();
    for _ in 0..radius {
        let prev = cur.clone();
        for y in 0..m.height() as i32 {
            for x in 0..m.width() as i32 {
                if prev.contains(x, y)
                    && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&(a, b)| !prev.contains(a, b))
                {
                    cur.set(x, y, false);
                }
            }
        }
    }
    cur
}

/// The original per-pixel even-odd lasso test.
fn naive_lasso(w: u32, h: u32, polygon: &[(i32, i32)]) -> SelectionMask {
    let mut m = SelectionMask::new(w, h);
    for py in 0..h as i32 {
        let yf = py as f32 + 0.5;
        for px in 0..w as i32 {
            let xf = px as f32 + 0.5;
            let mut inside = false;
            let mut j = polygon.len() - 1;
            for i in 0..polygon.len() {
                let (xi, yi) = (polygon[i].0 as f32 + 0.5, polygon[i].1 as f32 + 0.5);
                let (xj, yj) = (polygon[j].0 as f32 + 0.5, polygon[j].1 as f32 + 0.5);
                if ((yi > yf) != (yj > yf)) && (xf < (xj - xi) * (yf - yi) / (yj - yi) + xi) {
                    inside = !inside;
                }
                j = i;
            }
            m.set(px, py, inside);
        }
    }
    m
}

#[test]
fn expand_and_contract_match_iterative_definition() {
    let mut rng = Lcg(7);
    for case in 0..40 {
        let (w, h) = (1 + rng.next() % 17, 1 + rng.next() % 13);
        let density = [2, 10, 50, 90][case % 4];
        let m = random_mask(&mut rng, w, h, density);
        for radius in [1, 2, 3, 7] {
            let mut fast = m.clone();
            fast.expand(radius);
            assert_eq!(fast, naive_expand(&m, radius), "expand {w}x{h} r{radius}");
            let mut fast = m.clone();
            fast.contract(radius);
            assert_eq!(fast, naive_contract(&m, radius), "contract {w}x{h} r{radius}");
        }
    }
}

#[test]
fn lasso_matches_per_pixel_definition() {
    let mut rng = Lcg(11);
    for _ in 0..60 {
        let (w, h) = (1 + rng.next() % 20, 1 + rng.next() % 20);
        let n = 3 + rng.next() as usize % 9;
        let poly: Vec<(i32, i32)> =
            (0..n).map(|_| ((rng.next() % 30) as i32 - 5, (rng.next() % 30) as i32 - 5)).collect();
        let mut fast = SelectionMask::new(w, h);
        fast.select_lasso(&poly, SelectionMode::Replace);
        assert_eq!(fast, naive_lasso(w, h, &poly), "{w}x{h} {poly:?}");
    }
}

#[test]
fn mask_serializes_compactly_and_round_trips() {
    let mut rng = Lcg(3);
    for (w, h) in [(1, 1), (3, 5), (7, 7), (16, 3)] {
        let m = random_mask(&mut rng, w, h, 40);
        let json = serde_json::to_value(&m).unwrap();
        let bits = json["bits"].as_str().unwrap();
        assert_eq!(bits.len(), (w as usize * h as usize).div_ceil(4));
        let back: SelectionMask = serde_json::from_value(json).unwrap();
        assert_eq!(back, m);
    }
    let mut m = SelectionMask::new(4, 1);
    m.set(0, 0, true);
    m.set(3, 0, true);
    assert_eq!(serde_json::to_value(&m).unwrap()["bits"], "9");
}

#[test]
fn hostile_mask_json_is_rejected() {
    for bad in [
        r#"{"width":0,"height":1,"bits":""}"#,
        r#"{"width":100000,"height":100000,"bits":""}"#,
        r#"{"width":4,"height":1,"bits":"99"}"#,
        r#"{"width":4,"height":1,"bits":"g"}"#,
        r#"{"width":4,"height":1,"bits":"é"}"#,
        r#"{"width":4,"height":1,"bits":"9","extra":1}"#,
    ] {
        assert!(serde_json::from_str::<SelectionMask>(bad).is_err(), "{bad}");
    }
}
