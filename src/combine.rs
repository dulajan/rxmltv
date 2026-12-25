//! Combining channels that share one station: ČT :D by day and ČT art at night are one channel on the TV. In the
//! guide they are written as one channel, with the programmes of all of them in time order.
//!
//! A combination is written `ČT :D, ČT art` or `ČT :D, ČT art | ČT :D / ČT art`: the channels (each by XMLTV id, id on the
//! server or name, ignoring case and accents), then optionally `|` and the name of the combined channel. The first channel
//! is the one whose XMLTV id and logo the combined channel keeps.
#![cfg_attr(not(feature = "tui"), allow(dead_code))]

use std::collections::HashMap;
use std::sync::Arc;

use crate::import::parse_xmltv_time;
use crate::t;
use crate::{Channel, Programme};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combine {
    pub members: Vec<String>,
    pub name: Option<String>,
}

impl Combine {
    pub fn parse(line: &str) -> Result<Combine, String> {
        let (list, name) = match line.split_once('|') {
            Some((list, name)) => (list, Some(name.trim().to_string()).filter(|n| !n.is_empty())),
            None => (line, None),
        };
        let members: Vec<String> = list.split(',').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect();
        if members.len() < 2 {
            return Err(t!("A combination needs at least two channels.").to_string());
        }
        Ok(Combine { members, name })
    }

    pub fn to_line(&self) -> String {
        let mut line = self.members.join(", ");
        if let Some(name) = &self.name {
            line.push_str(&format!(" | {name}"));
        }
        line
    }
}

/// Letters and digits only, lower case, without accents: "ČT :D" and "ct d" are the same.
fn norm(text: &str) -> String {
    deunicode::deunicode(text).chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Which channel a member of a combination means: by XMLTV id, by id on the server, or by name.
pub fn find(member: &str, channels: &[Arc<Channel>]) -> Option<usize> {
    let wanted = norm(member);
    channels
        .iter()
        .position(|c| c.xml_id.eq_ignore_ascii_case(member) || c.id == member)
        .or_else(|| channels.iter().position(|c| !wanted.is_empty() && norm(&c.name) == wanted))
}

/// A combined channel: positions in the channel list, the first one is the one that is kept, and the name.
pub struct Group {
    pub members: Vec<usize>,
    pub name: String,
}

/// The combinations that can be made of these channels. A member that is not among them is left out (with a warning),
/// a combination of fewer than two channels does nothing, and a channel is in one combination only.
pub fn groups(combines: &[Combine], channels: &[Arc<Channel>]) -> Vec<Group> {
    let mut used = vec![false; channels.len()];
    let mut out = Vec::new();
    for combine in combines {
        let mut members: Vec<usize> = Vec::new();
        for member in &combine.members {
            match find(member, channels) {
                Some(i) if !used[i] && !members.contains(&i) => members.push(i),
                Some(_) => {}
                None => crate::progress::warn(t!("The channel \"{name}\" of a combination was not found.", name = member)),
            }
        }
        if members.len() < 2 {
            continue;
        }
        for &i in &members {
            used[i] = true;
        }
        let name = combine
            .name
            .clone()
            .unwrap_or_else(|| members.iter().map(|&i| channels[i].name.as_str()).collect::<Vec<_>>().join(" / "));
        out.push(Group { members, name });
    }
    out
}

/// The channels of a combination are downloaded together: when one of them is selected, the others come with it.
/// `all` is every channel of the server.
pub fn include_members(mut selected: Vec<Arc<Channel>>, all: &[Arc<Channel>], combines: &[Combine]) -> Vec<Arc<Channel>> {
    for combine in combines {
        if !combine.members.iter().any(|m| find(m, &selected).is_some()) {
            continue;
        }
        for member in &combine.members {
            if find(member, &selected).is_none() {
                if let Some(i) = find(member, all) {
                    selected.push(Arc::clone(&all[i]));
                }
            }
        }
    }
    selected
}

/// The items of several lists in one list, ordered by `key`; of two with the same key the first one stays.
pub fn merge_sorted<T>(lists: Vec<Vec<T>>, key: impl Fn(&T) -> i64) -> Vec<T> {
    let mut all: Vec<(i64, T)> = lists.into_iter().flatten().map(|item| (key(&item), item)).collect();
    all.sort_by_key(|(k, _)| *k);
    all.dedup_by_key(|(k, _)| *k);
    all.into_iter().map(|(_, item)| item).collect()
}

struct State {
    name: String,
    primary: Arc<Channel>,
    waiting: usize,
    lists: Vec<Vec<Programme>>,
}

/// Collects the programmes of the channels of each combination, and hands out the combined channel when all of them are here.
pub struct Combiner {
    group_of: HashMap<String, usize>,
    states: Vec<State>,
}

impl Combiner {
    pub fn new(groups: &[Group], channels: &[Arc<Channel>]) -> Combiner {
        let mut group_of = HashMap::new();
        let mut states = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            for &member in &group.members {
                group_of.insert(channels[member].xml_id.clone(), g);
            }
            states.push(State {
                name: group.name.clone(),
                primary: Arc::clone(&channels[group.members[0]]),
                waiting: group.members.len(),
                lists: Vec::new(),
            });
        }
        Combiner { group_of, states }
    }

    /// A channel that is in no combination comes straight back. One that is waits (None) until the last channel of its
    /// combination arrives; then the combined channel comes back, with all the programmes in time order.
    pub fn add(&mut self, channel: Arc<Channel>, list: Vec<Programme>) -> Option<(Arc<Channel>, Vec<Programme>)> {
        let Some(&g) = self.group_of.get(&channel.xml_id) else { return Some((channel, list)) };
        let state = &mut self.states[g];
        state.lists.push(list);
        state.waiting -= 1;
        if state.waiting > 0 {
            return None;
        }
        let merged = merge_sorted(std::mem::take(&mut state.lists), |p| parse_xmltv_time(&p.start).unwrap_or(0));
        let combined = Channel { name: state.name.clone(), ..(*state.primary).clone() };
        Some((Arc::new(combined), merged))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(id: &str, xml_id: &str, name: &str) -> Arc<Channel> {
        Arc::new(Channel { id: id.into(), name: name.into(), logo: None, xml_id: xml_id.into() })
    }

    fn list() -> Vec<Arc<Channel>> {
        vec![
            channel("10", "cz-ct-d-10", "ČT :D"),
            channel("11", "cz-ct-art-11", "ČT art"),
            channel("20", "cz-cs-film-20", "CS Film"),
            channel("21", "cz-cs-horror-21", "CS Horror"),
            channel("30", "cz-nova-30", "Nova"),
        ]
    }

    #[test]
    fn combinations_are_written_and_read() {
        let c = Combine::parse("ČT :D, ČT art | ČT :D / ČT art").unwrap();
        assert_eq!(c.members, vec!["ČT :D".to_string(), "ČT art".to_string()]);
        assert_eq!(c.name.as_deref(), Some("ČT :D / ČT art"));
        assert_eq!(Combine::parse(&c.to_line()).unwrap(), c);
        let plain = Combine::parse("a, b, c").unwrap();
        assert_eq!((plain.members.len(), plain.name.clone()), (3, None));
        assert_eq!(plain.to_line(), "a, b, c");
        assert!(Combine::parse("only one").is_err());
        assert!(Combine::parse("a | name").is_err());
        assert_eq!(Combine::parse("a, b |  ").unwrap().name, None);
    }

    #[test]
    fn a_channel_is_found_by_id_or_by_name() {
        let channels = list();
        assert_eq!(find("cz-ct-art-11", &channels), Some(1)); // the XMLTV id
        assert_eq!(find("CZ-CT-ART-11", &channels), Some(1)); // in any case
        assert_eq!(find("20", &channels), Some(2)); // the id on the server
        assert_eq!(find("ČT :D", &channels), Some(0)); // the name
        assert_eq!(find("ct d", &channels), Some(0)); // without accents and punctuation
        assert_eq!(find("cs horror", &channels), Some(3));
        assert_eq!(find("Prima", &channels), None);
        assert_eq!(find("", &channels), None);
    }

    #[test]
    fn groups_keep_the_first_channel_and_make_a_name() {
        let channels = list();
        let combines = vec![
            Combine::parse("ČT :D, ČT art").unwrap(),
            Combine::parse("cs film, cs horror | CS Film+Horror").unwrap(),
            Combine::parse("Nova, Prima").unwrap(), // Prima is not there: nothing to combine
            Combine::parse("ČT art, Nova").unwrap(), // ČT art is in a group already
        ];
        let groups = groups(&combines, &channels);
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].members.clone(), groups[0].name.as_str()), (vec![0, 1], "ČT :D / ČT art"));
        assert_eq!((groups[1].members.clone(), groups[1].name.as_str()), (vec![2, 3], "CS Film+Horror"));
    }

    #[test]
    fn the_other_channels_of_a_combination_come_with_a_selected_one() {
        let all = list();
        let selected = vec![Arc::clone(&all[0]), Arc::clone(&all[4])]; // ČT :D and Nova
        let combines = vec![Combine::parse("ČT :D, ČT art").unwrap(), Combine::parse("CS Film, CS Horror").unwrap()];
        let out = include_members(selected, &all, &combines);
        let names: Vec<&str> = out.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["ČT :D", "Nova", "ČT art"]); // CS Film is not selected: its group is left alone
    }

    #[test]
    fn programmes_of_the_channels_are_put_in_time_order() {
        let day = vec![(600, "morning"), (1200, "noon")];
        let night = vec![(2000, "night"), (100, "dawn")];
        let merged = merge_sorted(vec![night, day], |item| item.0);
        let names: Vec<&str> = merged.iter().map(|i| i.1).collect();
        assert_eq!(names, vec!["dawn", "morning", "noon", "night"]);
        // the same start twice: the first stays
        let twice = merge_sorted(vec![vec![(5, "a")], vec![(5, "b"), (6, "c")]], |item| item.0);
        assert_eq!(twice, vec![(5, "a"), (6, "c")]);
        assert!(merge_sorted::<(i64, &str)>(Vec::new(), |i| i.0).is_empty());
    }

    #[test]
    fn the_combiner_passes_other_channels_and_holds_the_group_back() {
        let channels = list();
        let groups = groups(&[Combine::parse("ČT :D, ČT art").unwrap()], &channels);
        let mut combiner = Combiner::new(&groups, &channels);
        // a channel in no group goes straight through
        let (through, programmes) = combiner.add(Arc::clone(&channels[4]), Vec::new()).unwrap();
        assert_eq!((through.name.as_str(), programmes.len()), ("Nova", 0));
        // the first of the group waits, the second one completes it
        assert!(combiner.add(Arc::clone(&channels[1]), Vec::new()).is_none());
        let (combined, _) = combiner.add(Arc::clone(&channels[0]), Vec::new()).unwrap();
        assert_eq!(combined.name, "ČT :D / ČT art");
        assert_eq!(combined.xml_id, "cz-ct-d-10"); // the first channel of the group is the one that is kept
    }
}
