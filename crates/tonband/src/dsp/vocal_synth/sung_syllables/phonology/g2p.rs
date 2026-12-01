//! English grapheme-to-phoneme (`G2P`) rules for `formant_v6`: irregular singing lexicon,
//! 4-way `ear` / `ow` / `ou` / `oo` / `ea` disambiguation, silent-letter (`h, wh, kn, gn, wr,
//! mb, bt, mn, lk, stle, sten`) and `qu/gu` handling, soft `g`/`c`, `gh -> /f/`, suffixes
//! (`-tion, -sion, -ture, -sure, -ous`), and voiced plural endings.

use super::{
    ConsonantArticulation, ConsonantPlace, DEFAULT_DIPHTHONG_START_FRAC, FiveFormantTarget,
    OW_DIPHTHONG_START_FRAC, VELAR_MID_BURST, alveolar_coda_sibilant, alveolar_sibilant_onset,
    coda_alveolar_t_stop, coda_unvoiced_stop, coda_voiced_stop, dental_fricative,
    glottal_aspirate_onset, is_ascii_consonant, is_ascii_vowel, liquid_glide_articulation,
    nasal_articulation, postalveolar_sibilant_onset, sibilant_cluster_onset,
    soft_labiodental_fricative, unvoiced_palatal_affricate, unvoiced_plosive,
    voiced_palatal_affricate, voiced_plosive, vowel_aa, vowel_ae, vowel_ah, vowel_ao, vowel_eh,
    vowel_er, vowel_ih, vowel_iy, vowel_ow_nucleus, vowel_schwa, vowel_uh, vowel_uw,
};

/// Returns `true` when `clean` has a silent `'l'` before `k, m, f, v, d` (`walk, calm, half, folk`).
#[must_use]
pub(in super::super) fn has_silent_l_coda(clean: &str) -> bool {
    matches!(
        clean,
        "walk"
            | "walks"
            | "walked"
            | "talk"
            | "talks"
            | "talked"
            | "chalk"
            | "stalk"
            | "stalks"
            | "balk"
            | "caulk"
            | "calm"
            | "calms"
            | "palm"
            | "palms"
            | "psalm"
            | "psalms"
            | "balm"
            | "qualm"
            | "alms"
            | "half"
            | "halves"
            | "behalf"
            | "calf"
            | "calves"
            | "halve"
            | "salve"
            | "could"
            | "would"
            | "should"
            | "folk"
            | "folks"
            | "yolk"
            | "yolks"
    )
}

/// Returns `true` when `clean` ends with a silent `'b'` after `'m'` (`climb, lamb, comb, tomb`).
#[must_use]
pub(in super::super) fn has_silent_b_coda(clean: &str) -> bool {
    let stem = clean.strip_suffix('s').unwrap_or(clean);
    matches!(
        stem,
        "climb"
            | "lamb"
            | "numb"
            | "thumb"
            | "comb"
            | "tomb"
            | "womb"
            | "bomb"
            | "dumb"
            | "limb"
            | "crumb"
            | "plumb"
    )
}

/// Returns `true` when `clean` ends with silent `'n'` after `'m'` (`hymn, autumn, column, solemn`).
#[must_use]
pub(in super::super) fn has_silent_n_after_m(clean: &str) -> bool {
    matches!(
        clean,
        "hymn" | "autumn" | "column" | "solemn" | "damn" | "condemn"
    )
}

/// Returns `true` when `clean` starts with a silent `'h'` (`hour, honest, honor, heir, herb`).
#[must_use]
fn has_silent_h_onset(clean: &str) -> bool {
    matches!(
        clean,
        "hour" | "hours" | "honest" | "honor" | "honour" | "honors" | "heir" | "heirs" | "herb"
    )
}

/// Returns `true` when `wh-` represents `/h/` rather than `/w/` (`who, whose, whom, whole`).
#[must_use]
fn is_wh_aspirate_word(clean: &str) -> bool {
    matches!(clean, "who" | "whose" | "whom" | "whole" | "wholly")
}

/// Returns `true` when initial `g` before `e/i/y` is soft `/dʒ/` (`gem, gin, gym, giant, gentle`).
#[must_use]
fn has_soft_g_onset(clean: &str) -> bool {
    matches!(
        clean,
        "gem"
            | "gems"
            | "gin"
            | "gym"
            | "gyms"
            | "gist"
            | "gel"
            | "gene"
            | "genes"
            | "gent"
            | "germ"
            | "germs"
            | "giant"
            | "giants"
            | "gentle"
            | "gently"
            | "ginger"
            | "gypsy"
            | "general"
            | "genius"
            | "gesture"
    )
}

/// Returns `true` when initial `ch` is hard Greek `/k/` (`chord, choir, chrome, chaos, anchor`).
#[must_use]
fn has_hard_ch_onset(clean: &str) -> bool {
    matches!(
        clean,
        "chord" | "chords" | "choir" | "choirs" | "chrome" | "chaos" | "ache" | "aches"
    )
}

/// Returns `true` when a trailing `-s` represents voiced `/z/` (vowels & voiced sonorants).
#[must_use]
pub(in super::super) fn is_voiced_plural_stem(clean: &str) -> bool {
    if matches!(
        clean,
        "is" | "as"
            | "his"
            | "was"
            | "has"
            | "does"
            | "goes"
            | "says"
            | "eyes"
            | "ours"
            | "yours"
            | "theirs"
            | "hers"
            | "these"
            | "those"
            | "whose"
            | "always"
    ) {
        return true;
    }
    if clean.ends_with("ss")
        || clean.ends_with("us")
        || matches!(
            clean,
            "this" | "thus" | "yes" | "bus" | "plus" | "gas" | "atlas" | "chaos" | "glass"
        )
    {
        return false;
    }
    let Some(stem) = clean.strip_suffix('s') else {
        return false;
    };
    if stem.len() < 2 {
        return false;
    }
    // Vowel/diphthong stems (`days, skies, glows, keys, seas, trees, shoes, blues, laws`).
    stem.ends_with("ay")
        || stem.ends_with("ey")
        || stem.ends_with("oy")
        || stem.ends_with("uy")
        || stem.ends_with("ie")
        || stem.ends_with("ee")
        || stem.ends_with("ea")
        || stem.ends_with("oo")
        || stem.ends_with("oe")
        || stem.ends_with("ue")
        || stem.ends_with("ew")
        || stem.ends_with("ow")
        || stem.ends_with("aw")
        || stem.ends_with("igh")
}

/// Detects English silent-`e` `...VCe` (or `...VCes`) words such as `"shine"`, `"home"`,
/// `"flame"`, `"name"`, `"fade"`, `"take"`, `"side"`, `"time"`, `"rise"`, `"stage"`.
#[must_use]
fn silent_e_vowel(clean: &str) -> Option<u8> {
    if matches!(
        clean,
        "the"
            | "she"
            | "he"
            | "we"
            | "me"
            | "be"
            | "are"
            | "were"
            | "there"
            | "where"
            | "have"
            | "give"
            | "gives"
            | "live"
            | "lives"
            | "love"
            | "loves"
            | "dove"
            | "doves"
            | "glove"
            | "gloves"
            | "above"
            | "shove"
            | "come"
            | "comes"
            | "some"
            | "one"
            | "once"
            | "done"
            | "none"
            | "gone"
            | "shone"
            | "move"
            | "moves"
            | "prove"
            | "proves"
            | "lose"
            | "whose"
            | "edge"
            | "hedge"
            | "ledge"
            | "pledge"
            | "bridge"
            | "ridge"
            | "judge"
            | "badge"
            | "dodge"
            | "lodge"
            | "dance"
            | "chance"
            | "glance"
            | "trance"
            | "stance"
            | "prince"
            | "since"
            | "rinse"
            | "sense"
            | "tense"
            | "dense"
            | "fence"
            | "hence"
            | "solve"
            | "solves"
            | "twelve"
            | "delve"
            | "shelve"
            | "valve"
            | "halve"
            | "pulse"
            | "else"
            | "false"
            | "ture"
            | "sure"
            | "measure"
            | "pleasure"
            | "treasure"
            | "nature"
            | "future"
            | "picture"
            | "league"
            | "vague"
            | "plague"
            | "rogue"
            | "vogue"
            | "tongue"
            | "buses"
            | "pluses"
            | "gases"
            | "yeses"
    ) || clean.ends_with("stle")
    {
        return None;
    }
    let stem = clean
        .strip_suffix("es")
        .filter(|s| s.len() >= 2)
        .unwrap_or_else(|| clean.strip_suffix('e').unwrap_or(""));
    let sb = stem.as_bytes();
    if sb.len() < 2 {
        return None;
    }
    let last_c = sb[sb.len() - 1];
    let prev_v = sb[sb.len() - 2];
    if is_ascii_consonant(last_c) && last_c != b'x' && is_ascii_vowel(prev_v) {
        if sb.len() >= 3 && is_ascii_vowel(sb[sb.len() - 3]) {
            let post_velar_u = sb[sb.len() - 3] == b'u'
                && sb.len() >= 4
                && matches!(sb[sb.len() - 4], b'q' | b'g');
            if !post_velar_u {
                return None;
            }
        }
        return Some(prev_v);
    }
    None
}

/// Strips trailing silent `'e'` so coda consonant classification finds the true spoken coda.
#[must_use]
pub(in super::super) fn effective_coda_stem(clean: &str) -> &str {
    if matches!(
        clean,
        "the"
            | "we"
            | "me"
            | "be"
            | "he"
            | "she"
            | "see"
            | "free"
            | "tree"
            | "knee"
            | "flee"
            | "three"
            | "glee"
            | "bee"
            | "fee"
            | "blue"
            | "true"
            | "clue"
            | "due"
            | "cue"
            | "sue"
            | "hue"
            | "glue"
            | "toe"
            | "foe"
            | "woe"
            | "doe"
            | "hoe"
            | "lie"
            | "die"
            | "tie"
            | "pie"
            | "vie"
            | "owe"
            | "awe"
            | "eye"
    ) {
        return "";
    }
    if matches!(
        clean,
        "are"
            | "were"
            | "fire"
            | "wire"
            | "tire"
            | "hire"
            | "dire"
            | "spire"
            | "quire"
            | "choir"
            | "desire"
            | "more"
            | "core"
            | "bore"
            | "tore"
            | "wore"
            | "sore"
            | "shore"
            | "store"
            | "score"
            | "snore"
            | "adore"
            | "before"
            | "here"
            | "mere"
            | "sere"
            | "care"
            | "dare"
            | "fare"
            | "bare"
            | "rare"
            | "mare"
            | "share"
            | "stare"
            | "spare"
            | "scare"
            | "flare"
            | "glare"
            | "square"
            | "aware"
            | "there"
            | "where"
            | "cure"
            | "pure"
            | "lure"
            | "sure"
            | "ture"
            | "four"
            | "pour"
            | "door"
            | "floor"
    ) || clean.ends_with("ture")
        || clean.ends_with("sure")
    {
        return "r";
    }
    if let Some(stem) = clean.strip_suffix('e')
        && stem.len() >= 2
        && stem.as_bytes().iter().any(|&b| is_ascii_vowel(b))
    {
        return stem;
    }
    clean
}

#[must_use]
fn lookup_irregular_sung_vowel(
    clean: &str,
    n_coup: f32,
) -> Option<(FiveFormantTarget, Option<FiveFormantTarget>, f32)> {
    let dip_ai = (
        vowel_aa(n_coup * 0.6),
        Some(vowel_ih(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_ey = (
        vowel_eh(n_coup * 0.6),
        Some(vowel_iy(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_ow = (
        vowel_ow_nucleus(n_coup * 0.7),
        Some(vowel_uh(n_coup)),
        OW_DIPHTHONG_START_FRAC,
    );
    let dip_au = (
        vowel_aa(n_coup * 0.6),
        Some(vowel_uw(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_ir = (
        vowel_ih(n_coup),
        Some(vowel_er(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_er = (
        vowel_eh(n_coup),
        Some(vowel_er(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let mono = |v: FiveFormantTarget| (v, None, DEFAULT_DIPHTHONG_START_FRAC);

    let res = match clean {
        // Schwa function words & common unstressed English suffixes (`-tion/-sion/-ous`).
        "the" | "tion" | "sion" | "ssion" | "cian" | "shun" | "ous" => mono(vowel_schwa(n_coup)),

        // `/aɪ/` irregulars (`igh, ind, ild, ign, imb, eigh-height, qu/gu, silent-s`).
        "i" | "eye" | "eyes" | "my" | "by" | "sky" | "skies" | "fly" | "flies" | "cry"
        | "cries" | "try" | "tries" | "dry" | "shy" | "why" | "high" | "highs" | "sigh"
        | "sighs" | "nigh" | "thigh" | "height" | "heights" | "fire" | "fires" | "wire"
        | "wires" | "higher" | "desire" | "choir" | "choirs" | "find" | "finds" | "mind"
        | "minds" | "kind" | "kinds" | "blind" | "windy" | "grind" | "bind" | "wild" | "child"
        | "mild" | "climb" | "climbs" | "sign" | "signs" | "align" | "design" | "resign"
        | "benign" | "guide" | "guides" | "guile" | "disguise" | "aisle" | "aisles" | "isle"
        | "island" | "knife" | "knives" | "knight" | "knights" | "write" | "writes" | "rhyme"
        | "rhymes" | "lie" | "lies" | "die" | "dies" | "tie" | "ties" | "pie" | "pies" => dip_ai,

        // `/eɪ/` irregulars (`great/break/steak, eigh/ei, ange, aste, ague, sten`).
        "day" | "days" | "way" | "ways" | "say" | "may" | "stay" | "stays" | "play" | "plays"
        | "ray" | "rays" | "grey" | "gray" | "they" | "eight" | "weight" | "weights" | "weigh"
        | "neigh" | "sleigh" | "freight" | "straight" | "vein" | "veins" | "reign" | "reigns"
        | "feign" | "deign" | "great" | "break" | "breaks" | "steak" | "steaks" | "yea"
        | "change" | "strange" | "range" | "angel" | "danger" | "taste" | "waste" | "haste"
        | "paste" | "chaste" | "hasten" | "chasten" | "vague" | "plague" | "ache" | "aches"
        | "gauge" => dip_ey,

        // `/oʊ/` (`ow` long set, `old/olt/oll/ost/oth`, `oul`, `ough`, `whole`, `folk`, `comb`).
        "go" | "goes" | "no" | "so" | "yo" | "lo" | "oh" | "low" | "lows" | "glow" | "glows"
        | "slow" | "slows" | "flow" | "flows" | "know" | "knows" | "show" | "shows" | "snow"
        | "snows" | "grow" | "grows" | "blow" | "blows" | "throw" | "throws" | "crow" | "crows"
        | "row" | "rows" | "tow" | "tows" | "mow" | "sow" | "bow" | "owe" | "owes" | "own"
        | "owns" | "known" | "shown" | "grown" | "flown" | "blown" | "thrown" | "sown" | "bowl"
        | "bowls" | "roll" | "rolls" | "toll" | "tolls" | "poll" | "stroll" | "scroll" | "soul"
        | "souls" | "shoulder" | "boulder" | "mold" | "mould" | "smolder" | "hold" | "holds"
        | "gold" | "cold" | "old" | "bold" | "told" | "fold" | "folds" | "sold" | "bolt"
        | "colt" | "jolt" | "volt" | "home" | "homes" | "comb" | "combs" | "gnome" | "folk"
        | "folks" | "yolk" | "yolks" | "lone" | "stone" | "stones" | "tone" | "tones" | "bone"
        | "bones" | "zone" | "phone" | "throne" | "hope" | "hopes" | "rose" | "close" | "chose"
        | "those" | "whole" | "wholly" | "wrote" | "rogue" | "vogue" | "ghost" | "ghosts"
        | "most" | "post" | "host" | "hosts" | "both" | "though" | "although" | "dough" | "toe"
        | "toes" | "foe" | "foes" | "woe" | "woes" => dip_ow,

        // `/aʊ/` (`ow` falling diphthong set, silent `h` `hour`, silent `b` `doubt`, `ough` `bough`).
        "now" | "how" | "cow" | "cows" | "vow" | "vows" | "brow" | "brows" | "wow" | "plow"
        | "allow" | "down" | "downs" | "town" | "towns" | "crown" | "crowns" | "brown"
        | "drown" | "drowns" | "frown" | "frowns" | "gown" | "gowns" | "clown" | "clowns"
        | "owl" | "owls" | "howl" | "howls" | "growl" | "prowl" | "foul" | "fowl" | "crowd"
        | "crowds" | "power" | "powers" | "tower" | "towers" | "flower" | "flowers" | "shower"
        | "hour" | "hours" | "our" | "ours" | "sour" | "flour" | "doubt" | "doubts" | "bough"
        | "plough" => dip_au,

        // Short `ea` -> `/ɛ/` + irregular `/ɛ/` (`said, says, any, many, friend, guess, debt, -stle`).
        "any" | "many" | "said" | "says" | "again" | "against" | "friend" | "friends" | "head"
        | "heads" | "dead" | "bread" | "breath" | "breaths" | "death" | "deaths" | "spread"
        | "thread" | "threads" | "tread" | "dread" | "sweat" | "threat" | "threats" | "deaf"
        | "meant" | "dealt" | "leapt" | "dreamt" | "wealth" | "health" | "stealth" | "realm"
        | "realms" | "cleanse" | "breast" | "heavy" | "heaven" | "feather" | "weather"
        | "leather" | "measure" | "pleasure" | "treasure" | "leisure" | "meadow" | "ready"
        | "steady" | "jealous" | "weapon" | "guess" | "guest" | "guests" | "debt" | "debts"
        | "wrestle" | "nestle" | "wreck" | "wren" | "gem" | "gems" | "gel" | "gent" | "gentle"
        | "edge" | "hedge" | "ledge" | "pledge" | "twelve" | "delve" | "shelve" | "sense"
        | "tense" | "dense" | "fence" | "hence" | "else" => mono(vowel_eh(n_coup)),

        // `/æ/` (`laugh, half/calf, lamb, castle, fasten, dance/chance, have`).
        "yeah" | "have" | "lamb" | "lambs" | "half" | "halves" | "behalf" | "calf" | "calves"
        | "halve" | "salve" | "laugh" | "laughs" | "dance" | "chance" | "glance" | "trance"
        | "stance" | "castle" | "fasten" | "gnat" | "wrap" | "wrath" | "badge" | "valve"
        | "plaid" => mono(vowel_ae(n_coup)),

        // `/iː/` (`key, people, league, kn-ee, wr-eath, ei-after-c, field/shield/piece`).
        "we" | "me" | "be" | "he" | "she" | "key" | "keys" | "people" | "league" | "unique"
        | "antique" | "knee" | "knees" | "kneel" | "wreath" | "gene" | "genes" | "seize"
        | "receive" | "deceive" | "ceiling" | "field" | "fields" | "shield" | "yield" | "wield"
        | "piece" | "niece" | "brief" | "chief" | "grief" | "thief" | "thieves" | "priest"
        | "believe" | "relieve" | "achieve" | "fiend" => mono(vowel_iy(n_coup)),

        // `/ɪ/` (`-sten, -stle, guilt/build, hymn, give/live, bridge/ridge, foreign`).
        "give" | "gives" | "live" | "lives" | "listen" | "glisten" | "christen" | "whistle"
        | "thistle" | "bristle" | "guilt" | "guilty" | "build" | "builds" | "built" | "guild"
        | "busy" | "gym" | "gyms" | "myth" | "myths" | "hymn" | "hymns" | "rhythm" | "knit"
        | "wrist" | "bridge" | "ridge" | "prince" | "since" | "rinse" | "foreign" | "sieve" => {
            mono(vowel_ih(n_coup))
        }

        // `/uː/` (`who/whose/whom, through, move/prove/lose, tomb/womb, group/soup/wound`).
        "to" | "do" | "who" | "whose" | "whom" | "two" | "you" | "youth" | "through" | "true"
        | "blue" | "blues" | "clue" | "clues" | "shoe" | "shoes" | "move" | "moves" | "prove"
        | "proves" | "lose" | "tomb" | "tombs" | "womb" | "group" | "groups" | "soup" | "wound"
        | "wounds" | "route" | "ghoul" | "truth" | "truths" | "knew" | "fruit" | "juice"
        | "bruise" | "cruise" | "suit" => mono(vowel_uw(n_coup)),

        // Short `oo` -> `/ʊ/` + `could/would/should, put/pull/push/full, wolf, woman, sugar`.
        "good" | "look" | "looks" | "book" | "books" | "took" | "shook" | "cook" | "cooks"
        | "hook" | "hooks" | "brook" | "crook" | "nook" | "rook" | "foot" | "wood" | "woods"
        | "stood" | "hood" | "wool" | "soot" | "hoof" | "put" | "puts" | "pull" | "pulls"
        | "full" | "push" | "bush" | "bull" | "bulls" | "could" | "would" | "should" | "wolf"
        | "wolves" | "woman" | "sugar" | "cushion" => mono(vowel_uh(n_coup)),

        // `/ʌ/` (`love/come/done, rough/tough/enough, touch/young, blood/flood, -mb, -stle, what`).
        "a" | "of" | "what" | "was" | "does" | "love" | "loves" | "dove" | "doves" | "glove"
        | "gloves" | "above" | "shove" | "come" | "comes" | "some" | "son" | "sons" | "ton"
        | "won" | "one" | "once" | "done" | "none" | "front" | "month" | "months" | "monk"
        | "tongue" | "tongues" | "sponge" | "among" | "touch" | "young" | "rough" | "tough"
        | "enough" | "country" | "couple" | "double" | "trouble" | "courage" | "cousin"
        | "southern" | "blood" | "flood" | "floods" | "sun" | "suns" | "run" | "runs" | "numb"
        | "thumb" | "thumbs" | "dumb" | "crumb" | "crumbs" | "plumb" | "subtle" | "hustle"
        | "rustle" | "bustle" | "judge" | "pulse" => mono(vowel_ah(n_coup)),

        // `/ɔː/` (`all/alk, ought/aught, cough/trough, four/pour/court, door/floor, warm/war, often`).
        "all" | "call" | "calls" | "fall" | "falls" | "false" | "wall" | "walls" | "tall"
        | "hall" | "halls" | "ball" | "balls" | "small" | "stall" | "walk" | "walks" | "walked"
        | "talk" | "talks" | "talked" | "chalk" | "stalk" | "balk" | "caulk" | "lost" | "cost"
        | "costs" | "frost" | "cross" | "moss" | "toss" | "boss" | "loss" | "soft" | "soften"
        | "often" | "off" | "cough" | "coughs" | "trough" | "long" | "longs" | "song" | "songs"
        | "strong" | "wrong" | "wrongs" | "gone" | "shone" | "dawn" | "dawns" | "lawn"
        | "drawn" | "gnaw" | "broad" | "for" | "or" | "nor" | "your" | "yours" | "more"
        | "four" | "fours" | "fourth" | "pour" | "pours" | "court" | "course" | "mourn"
        | "source" | "door" | "doors" | "floor" | "floors" | "warm" | "warms" | "warmth"
        | "warn" | "warns" | "war" | "wars" | "ward" | "swarm" | "dwarf" | "thought"
        | "thoughts" | "bought" | "brought" | "fought" | "sought" | "ought" | "wrought"
        | "caught" | "taught" | "daughter" => mono(vowel_ao(n_coup)),

        // 4-way `ear` #4: `/ɑː/` (`heart, hearts, hearth`) + `calm/palm/psalm, guard, honest/honor`.
        "are" | "far" | "star" | "stars" | "car" | "cars" | "bar" | "bars" | "scar" | "scars"
        | "jar" | "dark" | "spark" | "sparks" | "park" | "mark" | "marks" | "start" | "starts"
        | "part" | "parts" | "heart" | "hearts" | "hearth" | "arm" | "arms" | "charm" | "harm"
        | "calm" | "calms" | "palm" | "palms" | "psalm" | "psalms" | "balm" | "qualm" | "alms"
        | "guard" | "guards" | "guitar" | "large" | "charge" | "bomb" | "bombs" | "honest"
        | "honor" | "honour" | "knock" | "knot" | "watch" | "wash" | "want" | "wants"
        | "wander" | "swap" | "swan" | "squad" | "father" | "jostle" | "solemn" | "column"
        | "autumn" => mono(vowel_aa(n_coup)),

        // 4-way `ear` #3: `/ɝ/` (`earth, earn, learn, heard, pearl, search, yearn, early`) + `-ture`.
        "her" | "hers" | "were" | "herb" | "herbs" | "germ" | "germs" | "world" | "worlds"
        | "word" | "words" | "work" | "works" | "worm" | "worms" | "worse" | "worst" | "worth"
        | "burn" | "burns" | "turn" | "turns" | "hurt" | "hurts" | "curl" | "curls" | "bird"
        | "birds" | "first" | "girl" | "girls" | "swirl" | "thirst" | "birth" | "dirt"
        | "shirt" | "skirt" | "stir" | "stirs" | "firm" | "search" | "earth" | "earn" | "earns"
        | "earned" | "learn" | "learns" | "learned" | "heard" | "pearl" | "pearls" | "yearn"
        | "yearns" | "early" | "earnest" | "rehearse" | "journey" | "journal" | "courtesy"
        | "ture" | "sure" | "nurse" | "curse" | "purse" | "verse" => mono(vowel_er(n_coup)),

        // 4-way `ear` #1: `/ɪɹ/` (`ear, hear, near, fear, tear, clear, year, dear, gear, beard`).
        "ear" | "ears" | "hear" | "hears" | "near" | "nears" | "fear" | "fears" | "tear"
        | "tears" | "clear" | "clears" | "year" | "years" | "dear" | "gear" | "gears" | "rear"
        | "sear" | "shear" | "smear" | "spear" | "beard" | "weary" | "dreary" | "appear"
        | "here" | "beer" | "deer" | "cheer" | "cheers" | "peer" | "steer" | "sheer" | "sneer"
        | "pier" | "fierce" | "weird" => dip_ir,

        // 4-way `ear` #2: `/ɛɹ/` (`bear, pear, wear, swear`) + `air/are/eir` words (`heir`).
        "bear" | "bears" | "pear" | "pears" | "wear" | "wears" | "swear" | "swears" | "air"
        | "airs" | "fair" | "hair" | "hairs" | "pair" | "pairs" | "chair" | "chairs" | "stair"
        | "stairs" | "prayer" | "prayers" | "care" | "cares" | "dare" | "dares" | "fare"
        | "bare" | "rare" | "mare" | "share" | "shares" | "stare" | "stares" | "spare"
        | "scare" | "flare" | "glare" | "square" | "aware" | "there" | "where" | "their"
        | "theirs" | "heir" | "heirs" => dip_er,

        _ => return None,
    };
    Some(res)
}

/// Classifies primary vowel nucleus, optional offglide, and diphthong glide onset fraction.
#[must_use]
pub(in super::super) fn classify_syllable_vowel_with_timing(
    clean: &str,
    has_nasal_coda: bool,
) -> (FiveFormantTarget, Option<FiveFormantTarget>, f32) {
    let n_coup = if has_nasal_coda { 0.22 } else { 0.0 };
    if let Some(irregular) = lookup_irregular_sung_vowel(clean, n_coup) {
        return irregular;
    }
    let dip_ai = (
        vowel_aa(n_coup * 0.6),
        Some(vowel_ih(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_ey = (
        vowel_eh(n_coup * 0.6),
        Some(vowel_iy(n_coup)),
        DEFAULT_DIPHTHONG_START_FRAC,
    );
    let dip_ow = (
        vowel_ow_nucleus(n_coup * 0.7),
        Some(vowel_uh(n_coup)),
        OW_DIPHTHONG_START_FRAC,
    );
    let mono = |v: FiveFormantTarget| (v, None, DEFAULT_DIPHTHONG_START_FRAC);

    // Unstressed `-ous` suffix (`fa-mous`, `ner-vous`, `glo-ri-ous`) -> `/ə/`, never `/aʊ/`.
    if clean.len() >= 4 && clean.ends_with("ous") {
        return mono(vowel_schwa(0.0));
    }
    if clean.ends_with("tion") || clean.ends_with("sion") || clean.ends_with("cian") {
        return classify_tion_stem_vowel(clean, n_coup);
    }
    if clean.contains("air") || clean.ends_with("are") {
        return (
            vowel_eh(n_coup),
            Some(vowel_er(n_coup)),
            DEFAULT_DIPHTHONG_START_FRAC,
        );
    }
    if clean.contains("ear") || clean.contains("eer") || clean.contains("ier") {
        return (
            vowel_ih(n_coup),
            Some(vowel_er(n_coup)),
            DEFAULT_DIPHTHONG_START_FRAC,
        );
    }
    if clean.contains("eigh")
        || clean.contains("ai")
        || clean.contains("ay")
        || clean.contains("ey")
    {
        return dip_ey;
    }
    if clean.contains("oi") || clean.contains("oy") {
        return (
            vowel_ao(n_coup * 0.6),
            Some(vowel_ih(n_coup)),
            DEFAULT_DIPHTHONG_START_FRAC,
        );
    }
    let final_y_ai = clean.ends_with("uy")
        || (clean.ends_with('y')
            && clean.len() <= 3
            && !clean.as_bytes()[..clean.len() - 1]
                .iter()
                .any(|&b| is_ascii_vowel(b)));
    if clean.contains("igh") || (clean.ends_with("ye") && clean.len() >= 3) || final_y_ai {
        return dip_ai;
    }
    // Word-final `-ow`/`-ows` defaults to `/oʊ/` (`shadow, hollow, willow, meadow, fellow`),
    // because the closed `/aʊ/` set (`now, how, cow, vow, brow, wow, plow, allow`) is matched above.
    if clean.ends_with("ow") || clean.ends_with("ows") || clean.ends_with("owed") {
        return dip_ow;
    }
    if clean.contains("ou") || clean.contains("ow") {
        return (
            vowel_aa(n_coup * 0.6),
            Some(vowel_uw(n_coup)),
            DEFAULT_DIPHTHONG_START_FRAC,
        );
    }
    if clean.contains("oa") || clean.contains("oe") || clean.contains("oh") {
        return dip_ow;
    }
    if clean.contains("ee")
        || clean.contains("ea")
        || clean.contains("cei")
        || (clean.contains("ie") && !clean.ends_with("ies") && !clean.ends_with("ied"))
    {
        return mono(vowel_iy(n_coup));
    }
    if (clean.ends_with("ies") || clean.ends_with("ied")) && clean.len() <= 5 {
        return dip_ai;
    }
    if clean.contains("oo")
        || clean.contains("ew")
        || (clean.contains("ue") && !clean.starts_with("que") && !clean.starts_with("gue"))
    {
        return mono(vowel_uw(n_coup));
    }
    let has_broad_al = clean.ends_with("all")
        || clean.ends_with("alls")
        || clean.contains("alk")
        || clean.contains("alt")
        || clean.contains("ald")
        || clean.starts_with("alw")
        || clean == "also";
    if clean.contains("au") || clean.contains("aw") || has_broad_al || clean.contains("or") {
        return mono(vowel_ao(n_coup));
    }
    if clean.contains("ar") || clean.contains("ah") || clean.contains("aa") {
        return mono(vowel_aa(n_coup));
    }
    if clean.contains("er") || clean.contains("ir") || clean.contains("ur") {
        return mono(vowel_er(n_coup));
    }
    if let Some(sv) = silent_e_vowel(clean) {
        return match sv {
            b'a' => dip_ey,
            b'o' => dip_ow,
            b'e' => mono(vowel_iy(n_coup)),
            b'u' => mono(vowel_uw(n_coup)),
            _ => dip_ai,
        };
    }
    classify_short_single_vowel(clean, n_coup)
}

#[must_use]
fn classify_tion_stem_vowel(
    clean: &str,
    n_coup: f32,
) -> (FiveFormantTarget, Option<FiveFormantTarget>, f32) {
    let prefix = clean
        .strip_suffix("ssion")
        .or_else(|| clean.strip_suffix("tion"))
        .or_else(|| clean.strip_suffix("sion"))
        .or_else(|| clean.strip_suffix("cian"))
        .unwrap_or("");
    match prefix.as_bytes().last().copied() {
        Some(b'a') => (
            vowel_eh(n_coup * 0.6),
            Some(vowel_iy(n_coup)),
            DEFAULT_DIPHTHONG_START_FRAC,
        ),
        Some(b'o') => (
            vowel_ow_nucleus(n_coup * 0.7),
            Some(vowel_uh(n_coup)),
            OW_DIPHTHONG_START_FRAC,
        ),
        Some(b'i') => (vowel_ih(n_coup), None, DEFAULT_DIPHTHONG_START_FRAC),
        Some(b'u') => (vowel_uw(n_coup), None, DEFAULT_DIPHTHONG_START_FRAC),
        _ => (vowel_schwa(n_coup), None, DEFAULT_DIPHTHONG_START_FRAC),
    }
}

/// Finds the first spoken vowel letter, skipping silent `u` after `q`/`g` (`quick, quest, guess, guide`).
#[must_use]
fn find_spoken_primary_vowel(bytes: &[u8]) -> u8 {
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let silent_qu_gu = b == b'u'
            && i > 0
            && matches!(bytes[i - 1], b'q' | b'g')
            && bytes
                .get(i + 1)
                .is_some_and(|&nx| is_ascii_vowel(nx) || nx == b'y');
        if !silent_qu_gu && is_ascii_vowel(b) {
            return b;
        }
        i += 1;
    }
    bytes
        .iter()
        .skip(1)
        .copied()
        .find(|&b| b == b'y')
        .unwrap_or(b'a')
}

#[must_use]
fn classify_short_single_vowel(
    clean: &str,
    n_coup: f32,
) -> (FiveFormantTarget, Option<FiveFormantTarget>, f32) {
    let bytes = clean.as_bytes();
    let primary = find_spoken_primary_vowel(bytes);
    if primary == b'o' && bytes.len() <= 2 && bytes.ends_with(b"o") {
        return (
            vowel_ow_nucleus(n_coup * 0.7),
            Some(vowel_uh(n_coup)),
            OW_DIPHTHONG_START_FRAC,
        );
    }
    let single = match primary {
        b'i' | b'y' => vowel_ih(n_coup),
        b'e' if bytes.len() <= 2 && bytes.ends_with(b"e") => vowel_iy(n_coup),
        b'e' => vowel_eh(n_coup),
        b'o' => vowel_ao(n_coup),
        b'u' => vowel_ah(n_coup),
        _ if bytes.len() >= 3 && is_ascii_consonant(bytes[bytes.len() - 1]) => vowel_ae(n_coup),
        _ => vowel_aa(n_coup),
    };
    (single, None, DEFAULT_DIPHTHONG_START_FRAC)
}

/// Classifies syllable-onset consonant into manner, place, and calibrated `formant_v6` level.
#[must_use]
pub fn classify_onset_articulation(clean: &str) -> Option<ConsonantArticulation> {
    let bytes = clean.as_bytes();
    let first = *bytes.first()?;
    if is_ascii_vowel(first) || has_silent_h_onset(clean) {
        return None;
    }
    // Suffix & palatalized onset syllables (`-tion, -ssion, -cian, sure, sugar, -sion, -ture`).
    if matches!(clean, "tion" | "ssion" | "cian" | "shun" | "sure" | "sugar")
        || clean.starts_with("sh")
    {
        return Some(postalveolar_sibilant_onset(false));
    }
    if matches!(clean, "sion" | "zure" | "genre") {
        return Some(postalveolar_sibilant_onset(true));
    }
    if clean == "ture" {
        return Some(unvoiced_palatal_affricate(0.056, 0.21, 0.36));
    }
    if has_hard_ch_onset(clean) {
        return Some(unvoiced_plosive(
            ConsonantPlace::Velar,
            0.056,
            VELAR_MID_BURST,
            0.27,
        ));
    }
    if clean.starts_with("ch") {
        return Some(unvoiced_palatal_affricate(0.056, 0.21, 0.36));
    }
    let soft_sc = clean.starts_with("sc") && matches!(bytes.get(2), Some(b'e' | b'i' | b'y'));
    if soft_sc || clean.starts_with("ps") {
        return Some(alveolar_sibilant_onset(false));
    }
    if clean.starts_with("sk") || clean.starts_with("sc") || clean.starts_with("squ") {
        return Some(sibilant_cluster_onset(ConsonantPlace::Velar, 0.060, 0.48));
    }
    if clean.starts_with("st") {
        return Some(sibilant_cluster_onset(
            ConsonantPlace::Alveolar,
            0.058,
            0.46,
        ));
    }
    if clean.starts_with("sp") {
        return Some(sibilant_cluster_onset(
            ConsonantPlace::Bilabial,
            0.058,
            0.45,
        ));
    }
    if clean.starts_with("th") {
        return Some(classify_th_onset(clean));
    }
    if clean.starts_with("ph") {
        return Some(soft_labiodental_fricative(false, 0.058, 0.22, 0.18));
    }
    if clean.starts_with("kn") || clean.starts_with("gn") || clean.starts_with("pn") {
        return Some(nasal_articulation(ConsonantPlace::Alveolar, 0.042, 0.16));
    }
    if clean.starts_with("wr") || clean.starts_with("rh") {
        return Some(liquid_glide_articulation(ConsonantPlace::Retroflex, 0.044));
    }
    if is_wh_aspirate_word(clean) {
        return Some(glottal_aspirate_onset(0.068));
    }
    if clean.starts_with("wh") {
        return Some(liquid_glide_articulation(ConsonantPlace::LabialW, 0.042));
    }
    if has_soft_g_onset(clean) {
        return Some(voiced_palatal_affricate(0.040, 0.16, 0.16));
    }
    classify_single_onset_letter(first, bytes.get(1).copied())
}

#[must_use]
fn classify_th_onset(clean: &str) -> ConsonantArticulation {
    let voiced = matches!(
        clean,
        "the"
            | "this"
            | "that"
            | "these"
            | "those"
            | "they"
            | "them"
            | "their"
            | "theirs"
            | "there"
            | "then"
            | "than"
            | "though"
            | "thus"
            | "thy"
            | "thine"
    );
    if clean == "the" {
        dental_fricative(true, 0.030, 0.15, 0.065)
    } else if voiced {
        dental_fricative(true, 0.036, 0.16, 0.09)
    } else {
        dental_fricative(false, 0.062, 0.24, 0.23)
    }
}

#[must_use]
const fn classify_single_onset_letter(
    first: u8,
    second: Option<u8>,
) -> Option<ConsonantArticulation> {
    let soft_c = first == b'c' && matches!(second, Some(b'e' | b'i' | b'y'));
    match first {
        b's' | b'z' => Some(alveolar_sibilant_onset(first == b'z')),
        b'c' if soft_c => Some(alveolar_sibilant_onset(false)),
        b'f' | b'v' => Some(soft_labiodental_fricative(
            first == b'v',
            if first == b'v' { 0.044 } else { 0.058 },
            if first == b'v' { 0.17 } else { 0.22 },
            if first == b'v' { 0.10 } else { 0.18 },
        )),
        b'h' => Some(glottal_aspirate_onset(0.068)),
        b'p' => Some(unvoiced_plosive(
            ConsonantPlace::Bilabial,
            0.046,
            (760.0, 1_360.0, 680.0),
            0.23,
        )),
        b't' => Some(unvoiced_plosive(
            ConsonantPlace::Alveolar,
            0.052,
            (4_150.0, 6_250.0, 1_200.0),
            0.26,
        )),
        b'k' | b'c' | b'q' => Some(unvoiced_plosive(
            ConsonantPlace::Velar,
            0.056,
            VELAR_MID_BURST,
            0.27,
        )),
        b'b' => Some(voiced_plosive(ConsonantPlace::Bilabial, 980.0, 0.14)),
        b'd' => Some(voiced_plosive(ConsonantPlace::Alveolar, 2_550.0, 0.16)),
        b'g' => Some(voiced_plosive(ConsonantPlace::Velar, 1_540.0, 0.15)),
        b'j' => Some(voiced_palatal_affricate(0.040, 0.16, 0.16)),
        b'm' => Some(nasal_articulation(ConsonantPlace::Bilabial, 0.044, 0.17)),
        b'n' => Some(nasal_articulation(ConsonantPlace::Alveolar, 0.042, 0.17)),
        b'l' => Some(liquid_glide_articulation(
            ConsonantPlace::LateralClear,
            0.042,
        )),
        b'r' => Some(liquid_glide_articulation(ConsonantPlace::Retroflex, 0.044)),
        b'w' => Some(liquid_glide_articulation(ConsonantPlace::LabialW, 0.044)),
        b'y' => Some(liquid_glide_articulation(ConsonantPlace::Palatal, 0.040)),
        _ => None,
    }
}

#[must_use]
pub(in super::super) fn classify_single_coda_letter(
    last: u8,
    clean: &str,
) -> Option<ConsonantArticulation> {
    match last {
        b'm' => Some(nasal_articulation(ConsonantPlace::Bilabial, 0.066, 0.24)),
        b'n' => Some(nasal_articulation(ConsonantPlace::Alveolar, 0.060, 0.22)),
        b's' | b'z' => Some(alveolar_coda_sibilant(
            last == b'z' || is_voiced_plural_stem(clean),
        )),
        b'f' | b'v' => {
            let voiced = last == b'v' || clean == "of";
            Some(soft_labiodental_fricative(
                voiced,
                if voiced { 0.042 } else { 0.044 },
                if voiced { 0.15 } else { 0.16 },
                if voiced { 0.09 } else { 0.15 },
            ))
        }
        b'p' => Some(coda_unvoiced_stop(
            ConsonantPlace::Bilabial,
            (920.0, 1_680.0),
            0.18,
        )),
        b't' => Some(coda_alveolar_t_stop()),
        b'k' | b'c' => Some(coda_unvoiced_stop(
            ConsonantPlace::Velar,
            (1_680.0, 2_950.0),
            0.19,
        )),
        b'b' => Some(coda_voiced_stop(
            ConsonantPlace::Bilabial,
            (920.0, 1_580.0),
            0.14,
        )),
        b'd' => Some(coda_voiced_stop(
            ConsonantPlace::Alveolar,
            (1_850.0, 2_900.0),
            0.16,
        )),
        b'g' => Some(coda_voiced_stop(
            ConsonantPlace::Velar,
            (1_450.0, 2_450.0),
            0.15,
        )),
        b'l' => Some(liquid_glide_articulation(
            ConsonantPlace::LateralDark,
            0.058,
        )),
        b'r' => Some(liquid_glide_articulation(ConsonantPlace::Retroflex, 0.048)),
        _ => None,
    }
}
