//! Every record type that appears in FalloutNV.esm and its DLC masters.

use crate::Sig;

macro_rules! record_types {
    ($($variant:ident = $sig:literal, $desc:literal;)*) => {
        /// A top-level record type. Unknown signatures (from mods for other
        /// games, or corrupt files) map to [`RecordType::Unknown`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum RecordType {
            $($variant,)*
            Unknown(Sig),
        }

        impl RecordType {
            /// Every known type, in signature order.
            pub const ALL: &'static [RecordType] = &[$(RecordType::$variant,)*];

            pub fn from_sig(sig: Sig) -> Self {
                match &sig.0 {
                    $($sig => RecordType::$variant,)*
                    _ => RecordType::Unknown(sig),
                }
            }

            pub fn sig(self) -> Sig {
                match self {
                    $(RecordType::$variant => Sig(*$sig),)*
                    RecordType::Unknown(s) => s,
                }
            }

            /// Short human-readable description.
            pub fn description(self) -> &'static str {
                match self {
                    $(RecordType::$variant => $desc,)*
                    RecordType::Unknown(_) => "unknown record type",
                }
            }
        }
    };
}

record_types! {
    Achr = b"ACHR", "placed NPC";
    Acre = b"ACRE", "placed creature";
    Acti = b"ACTI", "activator";
    Addn = b"ADDN", "addon node (attached particle/light effect)";
    Alch = b"ALCH", "ingestible (food, drink, chem)";
    Aloc = b"ALOC", "media location controller (location-based music)";
    Amef = b"AMEF", "ammo effect";
    Ammo = b"AMMO", "ammunition";
    Anio = b"ANIO", "animated object";
    Arma = b"ARMA", "armor addon (body-part model)";
    Armo = b"ARMO", "armor and clothing";
    Aspc = b"ASPC", "acoustic space";
    Avif = b"AVIF", "actor value definition";
    Book = b"BOOK", "book or magazine";
    Bptd = b"BPTD", "body part data (dismemberment, VATS targets)";
    Cams = b"CAMS", "camera shot";
    Ccrd = b"CCRD", "caravan card";
    Cdck = b"CDCK", "caravan deck";
    Cell = b"CELL", "cell (interior or exterior grid square)";
    Chal = b"CHAL", "challenge";
    Chip = b"CHIP", "casino chip";
    Clas = b"CLAS", "class";
    Clmt = b"CLMT", "climate";
    Cmny = b"CMNY", "caravan money";
    Cont = b"CONT", "container";
    Cpth = b"CPTH", "camera path";
    Crea = b"CREA", "creature";
    Csno = b"CSNO", "casino";
    Csty = b"CSTY", "combat style";
    Debr = b"DEBR", "debris";
    Dehy = b"DEHY", "dehydration stage (hardcore mode)";
    Dial = b"DIAL", "dialogue topic";
    Dobj = b"DOBJ", "default object manager";
    Door = b"DOOR", "door";
    Eczn = b"ECZN", "encounter zone";
    Efsh = b"EFSH", "effect shader";
    Ench = b"ENCH", "object effect (enchantment)";
    Expl = b"EXPL", "explosion";
    Eyes = b"EYES", "eyes";
    Fact = b"FACT", "faction";
    Flst = b"FLST", "form list";
    Furn = b"FURN", "furniture";
    Glob = b"GLOB", "global variable";
    Gmst = b"GMST", "game setting";
    Gras = b"GRAS", "grass";
    Hair = b"HAIR", "hair";
    Hdpt = b"HDPT", "head part";
    Hung = b"HUNG", "hunger stage (hardcore mode)";
    Idle = b"IDLE", "idle animation";
    Idlm = b"IDLM", "idle marker";
    Imad = b"IMAD", "image space modifier";
    Imgs = b"IMGS", "image space";
    Imod = b"IMOD", "weapon mod";
    Info = b"INFO", "dialogue response";
    Ingr = b"INGR", "ingredient";
    Ipct = b"IPCT", "impact";
    Ipds = b"IPDS", "impact data set";
    Keym = b"KEYM", "key";
    Land = b"LAND", "landscape (terrain heights, normals, textures)";
    Lgtm = b"LGTM", "lighting template";
    Ligh = b"LIGH", "light";
    Lscr = b"LSCR", "load screen";
    Lsct = b"LSCT", "load screen type";
    Ltex = b"LTEX", "landscape texture";
    Lvlc = b"LVLC", "leveled creature";
    Lvli = b"LVLI", "leveled item";
    Lvln = b"LVLN", "leveled NPC";
    Mesg = b"MESG", "message";
    Mgef = b"MGEF", "base effect";
    Micn = b"MICN", "menu icon";
    Misc = b"MISC", "misc item";
    Mset = b"MSET", "media set";
    Mstt = b"MSTT", "movable static";
    Musc = b"MUSC", "music type";
    Navi = b"NAVI", "navmesh info map";
    Navm = b"NAVM", "navmesh";
    Note = b"NOTE", "note (holotape, text)";
    Npc = b"NPC_", "non-player character";
    Pack = b"PACK", "AI package";
    Perk = b"PERK", "perk";
    Pgre = b"PGRE", "placed grenade";
    Proj = b"PROJ", "projectile";
    Pwat = b"PWAT", "placeable water";
    Qust = b"QUST", "quest";
    Race = b"RACE", "race";
    Rads = b"RADS", "radiation stage";
    Rcct = b"RCCT", "recipe category";
    Rcpe = b"RCPE", "crafting recipe";
    Refr = b"REFR", "placed object reference";
    Regn = b"REGN", "region";
    Repu = b"REPU", "reputation";
    Rgdl = b"RGDL", "ragdoll";
    Scol = b"SCOL", "static collection";
    Scpt = b"SCPT", "script";
    Slpd = b"SLPD", "sleep deprivation stage (hardcore mode)";
    Soun = b"SOUN", "sound";
    Spel = b"SPEL", "actor effect (spell, ability, disease)";
    Stat = b"STAT", "static object";
    Tact = b"TACT", "talking activator";
    Term = b"TERM", "terminal";
    Tree = b"TREE", "tree";
    Txst = b"TXST", "texture set";
    Vtyp = b"VTYP", "voice type";
    Watr = b"WATR", "water type";
    Weap = b"WEAP", "weapon";
    Wrld = b"WRLD", "worldspace";
    Wthr = b"WTHR", "weather";
}

impl From<Sig> for RecordType {
    fn from(s: Sig) -> Self {
        RecordType::from_sig(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_all_107_vanilla_types() {
        assert_eq!(RecordType::ALL.len(), 107);
    }

    #[test]
    fn round_trips_every_signature() {
        for &t in RecordType::ALL {
            assert_eq!(RecordType::from_sig(t.sig()), t);
            assert!(!matches!(t, RecordType::Unknown(_)));
        }
        let odd = Sig(*b"ZZZZ");
        assert_eq!(RecordType::from_sig(odd), RecordType::Unknown(odd));
        assert_eq!(RecordType::from_sig(odd).sig(), odd);
    }

    #[test]
    fn signatures_are_sorted_and_unique() {
        let sigs: Vec<Sig> = RecordType::ALL.iter().map(|t| t.sig()).collect();
        assert!(sigs.windows(2).all(|w| w[0] < w[1]));
    }
}
