use std::collections::HashSet;
use std::fs;
use std::io::Read;

fn bounded_read(path: impl AsRef<Path>) -> std::io::Result<String> {
    let mut data = String::new();
    fs::File::open(path)?.take(512 * 1024 + 1).read_to_string(&mut data)?;
    if data.len() > 512 * 1024 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}
use std::path::{Component, Path, PathBuf};

#[derive(Debug)]
pub(super) struct InstalledGame {
    pub appid: u32,
    pub name: String,
    pub(super) directory: String,
}

fn vdf_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let mut fields = line.trim().strip_prefix('"')?.split('"');
    if fields.next()? != key {
        return None;
    }
    fields.next()?;
    fields.next()
}

fn normalized_path(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
        .to_lowercase()
}

fn parse_manifest(raw: &str, steamapps: &Path, appid: u32) -> Option<InstalledGame> {
    let field = |key| raw.lines().find_map(|line| vdf_field(line, key));
    if field("appid")?.parse::<u32>().ok()? != appid {
        return None;
    }
    let name: String = field("name")?
        .chars()
        .filter(|ch| !ch.is_control())
        .take(96)
        .collect();
    let folder = Path::new(field("installdir")?);
    let mut components = folder.components();
    if name.trim().is_empty()
        || !matches!(components.next(), Some(Component::Normal(_)))
        || components.next().is_some()
    {
        return None;
    }
    let directory = steamapps.join("common").join(folder);
    Some(InstalledGame {
        appid,
        name,
        directory: normalized_path(&directory),
    })
}

pub(super) fn load_libraries(roots: impl IntoIterator<Item = PathBuf>) -> Vec<InstalledGame> {
    let mut libraries = HashSet::new();
    for root in roots {
        let apps = root.join("steamapps");
        if let Ok(raw) = bounded_read(apps.join("libraryfolders.vdf")) {
            for path in raw.lines().filter_map(|line| vdf_field(line, "path")) {
                let path = PathBuf::from(path.replace(r"\\", r"\"));
                if path.is_absolute() && !path.to_string_lossy().starts_with(['\\','/']) && libraries.len() < 16 {
                    libraries.insert(path.join("steamapps"));
                }
            }
        }
        libraries.insert(apps);
    }
    let mut games = Vec::new();
    for package in libraries
        .into_iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flatten()
        .flatten()
        .take(4096)
    {
        let file = package.path();
        let Some(appid) = file
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix("appmanifest_"))
            .and_then(|name| name.strip_suffix(".acf"))
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        // Steam's shared runtime and desktop utilities may also have installed app manifests.
        if [228980, 431960, 629520].contains(&appid) {
            continue;
        }
        if let (Some(dir), Ok(raw)) = (file.parent(), bounded_read(&file))
            && let Some(game) = parse_manifest(&raw, dir, appid)
        {
            games.push(game);
        }
    }
    games
}

pub(super) fn identify<'a>(
    games: &'a [InstalledGame],
    executable: &Path,
) -> Option<&'a InstalledGame> {
    let path = normalized_path(executable);
    games
        .iter()
        .filter(|game| {
            path.strip_prefix(&game.directory)
                .is_some_and(|tail| tail.starts_with('/'))
        })
        .max_by_key(|game| game.directory.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_a_manifest_using_its_full_install_path() {
        let manifest =
            "\"appid\" \"4123\"\n\"name\" \"An Unknown Game\"\n\"installdir\" \"Game Folder\"";
        let game = parse_manifest(manifest, Path::new("G:/SteamLibrary/steamapps"), 4123).unwrap();
        let games = [game];
        assert_eq!(
            identify(
                &games,
                Path::new(
                    "g:/steamlibrary/steamapps/common/Game Folder/bin/Game-Win64-Shipping.exe"
                )
            )
            .unwrap()
            .name,
            "An Unknown Game"
        );
        assert!(
            identify(
                &games,
                Path::new(
                    "G:/SteamLibrary/steamapps/common/Game Folder Extra/Game-Win64-Shipping.exe"
                )
            )
            .is_none()
        );
        assert!(
            parse_manifest(
                &manifest.replace("Game Folder", "../outside"),
                Path::new("G:/SteamLibrary/steamapps"),
                4123
            )
            .is_none()
        );
    }
}
