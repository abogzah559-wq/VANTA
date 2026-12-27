//! The options of the settings window, by name in both languages, for the
//! command palette (`03` F2.1): `Ctrl+K` finds an option by its Arabic or
//! its English name, whichever the UI shows.
//!
//! A page adds its options as it is built, each with where it is (its row).
//! Names are compared folded: letter case, the Arabic marks (harakat,
//! tatweel) and the forms of a letter Arabic writers swap (alef with or
//! without hamza or madda, alef maqsura and yeh, teh marbuta and heh) do
//! not count. Best first: a name that starts with what was typed, then one
//! with a word starting with each word typed, then one that holds each
//! word typed; among those, the shorter name, then the order the pages
//! added them.

/// An option of the settings window: its names, its page's names, and
/// where it is (`T`: its row, to the app).
#[derive(Clone, Debug)]
pub struct Setting<T> {
    pub en: String,
    pub ar: String,
    pub page_en: String,
    pub page_ar: String,
    pub at: T,
    /// Its names folded, for matching.
    folded: [String; 2],
}

/// What names an option of an index that changes ([`Index::key`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    en: String,
    page_en: String,
    nth: usize,
}

fn same<T>(a: &Setting<T>, b: &Setting<T>) -> bool {
    a.en == b.en && a.page_en == b.page_en
}

/// The options, in the order of the pages, each page's as it added them.
#[derive(Clone, Debug)]
pub struct Index<T> {
    settings: Vec<Setting<T>>,
}

impl<T> Default for Index<T> {
    fn default() -> Self {
        Self {
            settings: Vec::new(),
        }
    }
}

/// How well a name matches what was typed: lower is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// The name starts with it.
    Starts,
    /// Each word typed starts a word of the name.
    Words,
    /// The name holds each word typed.
    Holds,
}

impl<T> Index<T> {
    /// Adds an option named `en` and `ar`, on the page named `page`
    /// (English, Arabic), found `at`.
    pub fn add(&mut self, en: &str, ar: &str, page: (&str, &str), at: T) {
        self.settings.push(Setting {
            folded: [fold(en), fold(ar)],
            en: en.to_owned(),
            ar: ar.to_owned(),
            page_en: page.0.to_owned(),
            page_ar: page.1.to_owned(),
            at,
        });
    }

    pub fn get(&self, i: usize) -> Option<&Setting<T>> {
        self.settings.get(i)
    }

    /// The place of the option named `en` (English) on page `page_en`.
    pub fn named(&self, en: &str, page_en: &str) -> Option<usize> {
        self.settings
            .iter()
            .position(|s| s.en == en && s.page_en == page_en)
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Setting<T>> {
        self.settings.get_mut(i)
    }

    /// What names option `i` whatever is added or replaced since: its
    /// name, its page's, and which of the page's of that name it is.
    pub fn key(&self, i: usize) -> Option<Key> {
        let s = self.settings.get(i)?;
        let nth = self.settings[..i].iter().filter(|o| same(o, s)).count();
        Some(Key {
            en: s.en.clone(),
            page_en: s.page_en.clone(),
            nth,
        })
    }

    /// The place of the option `key` names now.
    pub fn of(&self, key: &Key) -> Option<usize> {
        self.settings
            .iter()
            .enumerate()
            .filter(|(_, s)| s.en == key.en && s.page_en == key.page_en)
            .nth(key.nth)
            .map(|(i, _)| i)
    }

    /// `with` in place of the options `which` picks (a page's, made
    /// again), all in the order `by` gives (their pages'), each page's as
    /// it added them.
    pub fn replace(
        &mut self,
        which: impl Fn(&T) -> bool,
        with: Index<T>,
        by: impl Fn(&T) -> usize,
    ) {
        self.settings.retain(|s| !which(&s.at));
        self.settings.extend(with.settings);
        self.settings.sort_by_key(|s| by(&s.at));
    }

    pub fn len(&self) -> usize {
        self.settings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }

    /// The options whose name in either language matches `typed`, best
    /// first (see the module): their places in the index.
    pub fn find(&self, typed: &str) -> Vec<usize> {
        let typed = fold(typed);
        let words: Vec<&str> = typed.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let typed = words.join(" ");
        let mut found: Vec<(Rank, usize, usize)> = self
            .settings
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.folded
                    .iter()
                    .filter_map(|name| {
                        rank(name, &typed, &words).map(|r| (r, name.chars().count()))
                    })
                    .min()
                    .map(|(r, len)| (r, len, i))
            })
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, _, i)| i).collect()
    }
}

fn rank(name: &str, typed: &str, words: &[&str]) -> Option<Rank> {
    if name.starts_with(typed) {
        return Some(Rank::Starts);
    }
    let own: Vec<&str> = name.split_whitespace().collect();
    if words.iter().all(|w| own.iter().any(|o| o.starts_with(w))) {
        return Some(Rank::Words);
    }
    if words.iter().all(|w| name.contains(w)) {
        return Some(Rank::Holds);
    }
    None
}

/// `text` as names are compared (see the module): lower case, the Arabic
/// marks left out, each letter's forms as one, runs of space as one.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            // Harakat, the small high letters, the superscript alef; tatweel.
            '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}' => continue,
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            c if c.is_whitespace() || c == '-' || c == '_' => ' ',
            c => c,
        };
        if c == ' ' {
            if !space {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(c);
            space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index<u32> {
        let mut index = Index::default();
        let page = ("Capture", "الالتقاط");
        index.add("Instant replay", "الإعادة الفورية", page, 0);
        index.add("Record the microphone", "تسجيل الميكروفون", page, 1);
        index.add("Replay length", "مدة الإعادة", page, 2);
        index.add("Microphone", "الميكروفون", ("Audio", "الصوت"), 3);
        index
    }

    fn found(index: &Index<u32>, typed: &str) -> Vec<u32> {
        index
            .find(typed)
            .into_iter()
            .map(|i| index.get(i).map_or(99, |s| s.at))
            .collect()
    }

    #[test]
    fn letters_marks_and_forms_fold() {
        assert_eq!(fold("  Instant   REPLAY "), "instant replay");
        assert_eq!(fold("الإعادة"), "الاعاده");
        assert_eq!(fold("أَحْمَد"), "احمد");
        assert_eq!(fold("مستوى"), "مستوي");
        assert_eq!(fold("ســـلام"), "سلام");
        assert_eq!(fold("do-not-disturb"), "do not disturb");
    }

    #[test]
    fn either_language_finds_an_option() {
        let index = index();
        assert_eq!(found(&index, "instant"), vec![0]);
        assert_eq!(found(&index, "الفورية"), vec![0]);
        // Written without the hamza, the marbuta as heh: the name that
        // starts with it first.
        assert_eq!(found(&index, "الاعاده"), vec![0, 2]);
        assert_eq!(found(&index, "nothing like it"), Vec::<u32>::new());
        assert!(index.find("   ").is_empty());
    }

    #[test]
    fn best_first() {
        let index = index();
        // Starts with it, then a word that starts with it (shorter first).
        assert_eq!(found(&index, "micro"), vec![3, 1]);
        assert_eq!(found(&index, "replay"), vec![2, 0]);
        // Each word, in any order.
        assert_eq!(found(&index, "length replay"), vec![2]);
        // Held inside a word only.
        assert_eq!(found(&index, "phone"), vec![3, 1]);
    }

    /// A page made again: its options are where they were, and what named
    /// one before names the same one after.
    #[test]
    fn a_page_s_options_are_replaced_in_place() {
        let mut index = index();
        let audio = ("Audio", "الصوت");
        // Two of one name on a page.
        index.add("Microphone", "الميكروفون", audio, 4);
        let keys: Vec<Key> = (0..index.len()).filter_map(|i| index.key(i)).collect();
        assert_eq!(keys.len(), 5);
        let places: Vec<_> = keys.iter().map(|k| index.of(k)).collect();
        assert_eq!(places, (0..5).map(Some).collect::<Vec<_>>());
        // Capture again, without its second option, and one more.
        let mut again = Index::default();
        let page = ("Capture", "الالتقاط");
        again.add("Instant replay", "الإعادة الفورية", page, 10);
        again.add("Replay length", "مدة الإعادة", page, 12);
        again.add("Countdown", "العد التنازلي", page, 13);
        let page_of = |at: &u32| usize::from(matches!(at % 10, 3 | 4) && *at < 10);
        index.replace(|at| page_of(at) == 0, again, page_of);
        let at: Vec<u32> = (0..index.len())
            .filter_map(|i| index.get(i).map(|s| s.at))
            .collect();
        assert_eq!(at, vec![10, 12, 13, 3, 4]);
        let now: Vec<Option<u32>> = keys
            .iter()
            .map(|k| index.of(k).and_then(|i| index.get(i)).map(|s| s.at))
            .collect();
        assert_eq!(now, vec![Some(10), None, Some(12), Some(3), Some(4)]);
    }
}
