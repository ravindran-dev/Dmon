use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use tempfile::NamedTempFile;

pub fn load(path: &Path) -> Value {
    let data: Value = File::open(path)
        .ok()
        .and_then(|file| serde_json::from_reader(file).ok())
        .unwrap_or_else(|| json!({}));
    json!({ "data": data })
}

pub fn save(path: &Path, data: Value) -> Value {
    match write_state(path, &data) {
        Ok(()) => json!({"saved": true}),
        Err(error) => json!({"error": error.to_string()}),
    }
}

fn write_state(path: &Path, data: &Value) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let mut temp = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(temp.as_file_mut(), data).map_err(io::Error::other)?;
    temp.as_file_mut().write_all(b"\n")?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn state_round_trips_existing_and_unknown_fields_into_a_private_file() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("dmon/gaming.json");
        let data =
            json!({"favorites":["epic:Fixture"],"custom":{"game":{"name":"Café"}},"extra":42});
        assert_eq!(save(&path, data.clone()), json!({"saved": true}));
        assert_eq!(load(&path)["data"], data);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
