//! All builds that some features and systems lead to, tried at the same time.
use super::When;

/// So many names can be on or off.
pub(super) const NAMES: usize = 12;
const WORDS: usize = 1 << (NAMES - 6);

/// Some of the builds, with one bit for each. The names that are on in a build
/// are the ones in its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Builds([u64; WORDS]);

impl Builds {
    pub const ALL: Self = Self([u64::MAX; WORDS]);
    pub const NONE: Self = Self([0; WORDS]);

    /// Those in which one of the names is on.
    pub fn with(name: usize) -> Self {
        // The names after the sixth decide about whole words.
        const WITHIN: [u64; 6] = [
            0xaaaa_aaaa_aaaa_aaaa,
            0xcccc_cccc_cccc_cccc,
            0xf0f0_f0f0_f0f0_f0f0,
            0xff00_ff00_ff00_ff00,
            0xffff_0000_ffff_0000,
            0xffff_ffff_0000_0000,
        ];
        Self(std::array::from_fn(|word| match WITHIN.get(name) {
            Some(bits) => *bits,
            None if word >> (name - 6) & 1 == 1 => u64::MAX,
            None => 0,
        }))
    }

    pub fn and(self, other: Self) -> Self {
        Self(std::array::from_fn(|at| self.0[at] & other.0[at]))
    }

    pub fn or(self, other: Self) -> Self {
        Self(std::array::from_fn(|at| self.0[at] | other.0[at]))
    }

    pub fn not(self) -> Self {
        Self(self.0.map(|word| !word))
    }
}

/// The builds in which a condition surely holds, and those in which it surely
/// does not. Both can lack the same build, if a name in it is unknown.
#[derive(Clone, Copy)]
pub(super) struct Known {
    pub yes: Builds,
    pub no: Builds,
}

impl Known {
    pub const NOTHING: Self = Self {
        yes: Builds::NONE,
        no: Builds::NONE,
    };

    pub fn exactly(yes: Builds) -> Self {
        Self { yes, no: yes.not() }
    }

    /// Find them for a condition, from those for each name in it.
    pub fn new(when: &When, name: &impl Fn(&When) -> Self) -> Self {
        match when {
            When::Feature(_) | When::Other(_) => name(when),
            When::All(list) => {
                let all = Self::exactly(Builds::ALL);
                list.iter().fold(all, |all, one| {
                    let one = Self::new(one, name);
                    Self {
                        yes: all.yes.and(one.yes),
                        no: all.no.or(one.no),
                    }
                })
            }
            When::Any(list) => {
                let none = Self::exactly(Builds::NONE);
                list.iter().fold(none, |any, one| {
                    let one = Self::new(one, name);
                    Self {
                        yes: any.yes.or(one.yes),
                        no: any.no.and(one.no),
                    }
                })
            }
            When::Not(inner) => {
                let inner = Self::new(inner, name);
                Self {
                    yes: inner.no,
                    no: inner.yes,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every build one after another, as the definition says.
    fn slowly(when: &When, unknown: &str) -> (Vec<bool>, Vec<bool>) {
        let names: Vec<_> = ('a'..='l').map(String::from).collect();
        let builds = (0..1 << NAMES).map(|build: usize| {
            when.holds(&|name| {
                let name = name.feature().unwrap();
                let at = names.iter().position(|one| one == name).unwrap();
                (name != unknown).then_some(build >> at & 1 == 1)
            })
        });
        let builds: Vec<_> = builds.collect();
        let are = |value| builds.iter().map(|one| *one == Some(value)).collect();
        (are(true), are(false))
    }

    #[test]
    fn all_builds_at_once_are_the_same_as_one_after_another() {
        let list = |builds: Builds| -> Vec<bool> {
            let bit = |at: usize| builds.0[at / 64] >> (at % 64) & 1 == 1;
            (0..1 << NAMES).map(bit).collect()
        };
        for text in [
            r#"feature = "a""#,
            r#"feature = "l""#,
            r#"not(feature = "g")"#,
            "all()",
            "any()",
            r#"all(feature = "a", any(feature = "f", not(feature = "g")), feature = "l")"#,
            r#"any(all(feature = "b", feature = "h"), not(any(feature = "c", feature = "k")))"#,
            r#"not(all(not(feature = "d"), feature = "e", not(feature = "f")))"#,
        ] {
            let when = When::read(text).unwrap();
            for unknown in ["", "g", "f"] {
                let known = Known::new(&when, &|name| {
                    let name = name.feature().unwrap();
                    if name == unknown {
                        return Known::NOTHING;
                    }
                    Known::exactly(Builds::with(usize::from(name.as_bytes()[0] - b'a')))
                });
                let (yes, no) = slowly(&when, unknown);
                assert!(list(known.yes) == yes, "{text} without {unknown}");
                assert!(list(known.no) == no, "{text} without {unknown}");
            }
        }
    }
}
