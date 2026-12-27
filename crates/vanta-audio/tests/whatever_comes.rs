//! The sound's way with whatever comes (`06` M7): some hundred odd cases
//! each time, and as long as one likes with `VANTA_ANY_MINUTES`; from case
//! `VANTA_ANY_FROM` on (that one alone in no minutes).

mod any;

/// Numbers that look like chance and are the same each time.
struct Chance(u64);

impl Chance {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn case(&mut self) -> Vec<u8> {
        let long = self.next() as usize % 4096;
        (0..long).map(|_| self.next() as u8).collect()
    }
}

fn tried(seed: u64) {
    let case = Chance(seed).case();
    if let Err(e) = std::panic::catch_unwind(|| any::run(&case)) {
        eprintln!("case {seed}");
        std::panic::resume_unwind(e);
    }
}

#[test]
fn whatever_comes_the_next_voice_is_heard() {
    any::run(&[]);
    (1..=150).for_each(tried);
}

#[test]
#[ignore = "as long as VANTA_ANY_MINUTES says"]
fn whatever_comes_for_a_long_while() {
    let set = |name: &str, or: u64| std::env::var(name).map_or(or, |v| v.parse().unwrap());
    let (minutes, from) = (set("VANTA_ANY_MINUTES", 1), set("VANTA_ANY_FROM", 1_000));
    let begun = std::time::Instant::now();
    let mut seed = from;
    loop {
        tried(seed);
        seed += 1;
        if begun.elapsed().as_secs() >= minutes * 60 {
            break;
        }
    }
    println!("{} cases", seed - from);
}
