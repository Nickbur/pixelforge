//! The pictures next to the open one: Previous and Next walk the folder in
//! the order a file manager shows it (spec PF9).

use super::decode::is_supported;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Siblings {
    files: Vec<PathBuf>,
    at: usize,
}

impl Siblings {
    /// The pictures in the folder of `path`. A picture the folder can't list
    /// any more (or of a format that doesn't open) still has its own place.
    pub fn around(path: &Path) -> Siblings {
        let mut files: Vec<PathBuf> = path
            .parent()
            .and_then(|folder| std::fs::read_dir(folder).ok())
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|file| is_supported(file) && !is_hidden(file))
                    .collect()
            })
            .unwrap_or_default();
        if !files.iter().any(|file| file == path) {
            files.push(path.to_path_buf());
        }
        files.sort_by(|a, b| natural(&name(a), &name(b)));
        let at = files.iter().position(|file| file == path).unwrap_or(0);
        Siblings { files, at }
    }

    /// The picture `step` places away, around the ends.
    pub fn step(&self, step: isize) -> Option<&PathBuf> {
        if self.files.len() < 2 {
            return None;
        }
        let at = (self.at as isize + step).rem_euclid(self.files.len() as isize);
        self.files.get(at as usize)
    }

    /// The place of the open picture, counted from one, and the total.
    pub fn place(&self) -> (usize, usize) {
        (self.at + 1, self.files.len())
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// macOS leaves "._name.jpg" companions on foreign disks; they are not
/// pictures.
fn is_hidden(path: &Path) -> bool {
    name(path).starts_with('.')
}

/// "img2" before "img10": runs of digits compare as numbers.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a_rest, mut b_rest) = (a, b);
    loop {
        match (a_rest.chars().next(), b_rest.chars().next()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x_digits, x_after) = digits(a_rest);
                let (y_digits, y_after) = digits(b_rest);
                let (x_number, y_number) = (
                    x_digits.trim_start_matches('0'),
                    y_digits.trim_start_matches('0'),
                );
                let order = x_number
                    .len()
                    .cmp(&y_number.len())
                    .then_with(|| x_number.cmp(y_number));
                if order != Ordering::Equal {
                    return order;
                }
                (a_rest, b_rest) = (x_after, y_after);
            }
            (Some(x), Some(y)) if x == y => {
                a_rest = &a_rest[x.len_utf8()..];
                b_rest = &b_rest[y.len_utf8()..];
            }
            (Some(x), Some(y)) => return x.cmp(&y),
        }
    }
}

fn digits(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text.split_at(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn numbers_in_names_sort_as_numbers() {
        let mut names = ["img10", "img2", "img02", "a", "img2b", "img", "Б", "А"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            ["a", "img", "img02", "img2", "img2b", "img10", "А", "Б"]
        );
    }

    #[test]
    fn previous_and_next_walk_the_folder_and_wrap() {
        let folder = Folder::new("siblings");
        for name in ["p10.png", "p2.png", "p1.jpg"] {
            folder.picture(name, 2, 2);
        }
        std::fs::write(folder.0.join("notes.txt"), "").unwrap();
        std::fs::write(folder.0.join("._p1.jpg"), "").unwrap();
        let siblings = Siblings::around(&folder.0.join("p2.png"));
        assert_eq!(siblings.place(), (2, 3));
        assert!(siblings.step(1).unwrap().ends_with("p10.png"));
        assert!(siblings.step(2).unwrap().ends_with("p1.jpg"));
        assert!(siblings.step(-2).unwrap().ends_with("p10.png"));
        assert_eq!(siblings.files().len(), 3);
    }

    #[test]
    fn a_lone_or_unlisted_picture_has_no_neighbours() {
        let folder = Folder::new("alone");
        let siblings = Siblings::around(&folder.picture("only.png", 2, 2));
        assert_eq!((siblings.place(), siblings.step(1)), ((1, 1), None));
        let gone = Siblings::around(&folder.0.join("gone/away.png"));
        assert_eq!(gone.place(), (1, 1));
    }
}
