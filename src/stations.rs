//! Station catalogue.
//!
//! La Patate Douce is a RadioKing station; the FIP channels are served by
//! Radio France's Icecast infrastructure. All streams are MP3 so that a single
//! decoder path is enough.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// RadioKing public widget API + `play.radioking.io` stream.
    RadioKing,
    /// Radio France `livemeta` API + `icecast.radiofrance.fr` stream.
    RadioFrance,
}

#[derive(Clone, Copy, Debug)]
pub struct Station {
    /// Stable CLI / config identifier.
    pub key: &'static str,
    pub name: &'static str,
    /// Group shown in the station list.
    pub group: &'static str,
    pub tagline: &'static str,
    pub stream_url: &'static str,
    pub provider: Provider,
    /// RadioKing slug, or Radio France station id.
    pub provider_id: &'static str,
    pub website: &'static str,
}

const RK_STREAM: &str = "https://play.radioking.io/radio-jockey/472984";
const RK_SITE: &str = "https://www.lapatatedouceradio.com/";
const FIP_SITE: &str = "https://www.radiofrance.fr/fip";

pub static STATIONS: &[Station] = &[
    Station {
        key: "patate",
        name: "La Patate Douce",
        group: "La Patate Douce",
        tagline: "Disco, funk, afro-soul & house",
        stream_url: RK_STREAM,
        provider: Provider::RadioKing,
        provider_id: "radio-jockey",
        website: RK_SITE,
    },
    Station {
        key: "fip",
        name: "FIP",
        group: "FIP",
        tagline: "La radio la plus éclectique du monde",
        stream_url: "https://icecast.radiofrance.fr/fip-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "7",
        website: FIP_SITE,
    },
    Station {
        key: "fip-rock",
        name: "FIP Rock",
        group: "FIP",
        tagline: "De Bowie à Radiohead, de Lou Reed à Miossec",
        stream_url: "https://icecast.radiofrance.fr/fiprock-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "64",
        website: FIP_SITE,
    },
    Station {
        key: "fip-jazz",
        name: "FIP Jazz",
        group: "FIP",
        tagline: "Bebop, afro jazz, salsa, bossa, blues",
        stream_url: "https://icecast.radiofrance.fr/fipjazz-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "65",
        website: FIP_SITE,
    },
    Station {
        key: "fip-groove",
        name: "FIP Groove",
        group: "FIP",
        tagline: "Soul, funk et disco sans modération",
        stream_url: "https://icecast.radiofrance.fr/fipgroove-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "66",
        website: FIP_SITE,
    },
    Station {
        key: "fip-monde",
        name: "FIP Monde",
        group: "FIP",
        tagline: "Un tour du monde des musiques",
        stream_url: "https://icecast.radiofrance.fr/fipworld-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "69",
        website: FIP_SITE,
    },
    Station {
        key: "fip-nouveautes",
        name: "FIP Nouveautés",
        group: "FIP",
        tagline: "Les sorties du moment",
        stream_url: "https://icecast.radiofrance.fr/fipnouveautes-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "70",
        website: FIP_SITE,
    },
    Station {
        key: "fip-reggae",
        name: "FIP Reggae",
        group: "FIP",
        tagline: "Roots, dub, dancehall et plus",
        stream_url: "https://icecast.radiofrance.fr/fipreggae-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "71",
        website: FIP_SITE,
    },
    Station {
        key: "fip-electro",
        name: "FIP Electro",
        group: "FIP",
        tagline: "House, techno, ambient, downtempo",
        stream_url: "https://icecast.radiofrance.fr/fipelectro-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "74",
        website: FIP_SITE,
    },
    Station {
        key: "fip-metal",
        name: "FIP Metal",
        group: "FIP",
        tagline: "Métal et ses satellites",
        stream_url: "https://icecast.radiofrance.fr/fipmetal-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "77",
        website: FIP_SITE,
    },
    Station {
        key: "fip-pop",
        name: "FIP Pop",
        group: "FIP",
        tagline: "Pop d'hier, d'aujourd'hui et de demain",
        stream_url: "https://icecast.radiofrance.fr/fippop-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "78",
        website: FIP_SITE,
    },
    Station {
        key: "fip-hiphop",
        name: "FIP Hip-Hop",
        group: "FIP",
        tagline: "Des Last Poets à Little Simz",
        stream_url: "https://icecast.radiofrance.fr/fiphiphop-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "95",
        website: FIP_SITE,
    },
    Station {
        key: "fip-sacre",
        name: "FIP Sacré français",
        group: "FIP",
        tagline: "La webradio des francophiles",
        stream_url: "https://icecast.radiofrance.fr/fipsacrefrancais-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "96",
        website: FIP_SITE,
    },
    Station {
        key: "fip-cultes",
        name: "FIP Cultes",
        group: "FIP",
        tagline: "Les titres devenus intemporels",
        stream_url: "https://icecast.radiofrance.fr/fipcultes-midfi.mp3?id=radiofrance",
        provider: Provider::RadioFrance,
        provider_id: "709",
        website: FIP_SITE,
    },
];

pub fn find(key: &str) -> Option<usize> {
    STATIONS.iter().position(|s| s.key == key)
}

/// Indexes of stations grouped for the list, in catalogue order.
pub fn grouped() -> Vec<(&'static str, Vec<usize>)> {
    let mut groups: Vec<(&'static str, Vec<usize>)> = Vec::new();
    for (i, station) in STATIONS.iter().enumerate() {
        match groups.last_mut() {
            Some((name, items)) if *name == station.group => items.push(i),
            _ => groups.push((station.group, vec![i])),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_findable() {
        for (i, station) in STATIONS.iter().enumerate() {
            assert_eq!(find(station.key), Some(i));
        }
        let mut keys: Vec<_> = STATIONS.iter().map(|s| s.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), STATIONS.len());
    }

    #[test]
    fn every_stream_is_mp3() {
        for station in STATIONS {
            assert!(
                station.stream_url.contains("midfi.mp3")
                    || station.stream_url.contains("radioking.io"),
                "{} is not an MP3 stream",
                station.key
            );
        }
    }
}
