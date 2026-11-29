use super::*;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    sha256: String,
    data: Data,
}
pub(super) struct Writer {
    path: PathBuf,
    _lock: File,
    state: Mutex<Data>,
    poisoned: std::sync::atomic::AtomicBool,
}
impl Writer {
    fn lock(path: &Path) -> Result<(PathBuf, File), RuntimeError> {
        let path = std::path::absolute(path).map_err(super::super::store::storage)?;
        let parent = path
            .parent()
            .ok_or_else(|| invalid("cassette path needs a parent"))?;
        if !parent.is_dir() {
            return Err(invalid(
                "create the explicit cassette parent directory first",
            ));
        }
        let mut lock = path.as_os_str().to_os_string();
        lock.push(".lock");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(PathBuf::from(lock))
            .map_err(super::super::store::storage)?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .map_err(|_| invalid("cassette has an active recorder"))?;
        Ok((path, lock))
    }
    pub(super) fn create(path: &Path, data: Data) -> Result<Self, RuntimeError> {
        let (path, lock) = Self::lock(path)?;
        // Holding the separate persistent OS lock makes create-only admission
        // atomic among cooperating recorders; an existing file is never reset.
        let reserved = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(super::super::store::storage)?;
        reserved.sync_all().map_err(super::super::store::storage)?;
        drop(reserved);
        let writer = Self {
            path,
            _lock: lock,
            state: Mutex::new(data.clone()),
            poisoned: false.into(),
        };
        writer.write(&data)?;
        Ok(writer)
    }
    pub(super) fn open(path: &Path, expected: &CassetteContract) -> Result<Self, RuntimeError> {
        let (path, lock) = Self::lock(path)?;
        let snapshot = load(&path)?;
        if &snapshot.data.contract != expected {
            return Err(invalid("recording identity/configuration changed"));
        }
        if snapshot.data.sealed.is_some() {
            return Err(invalid("sealed cassette is immutable"));
        }
        snapshot.data.transcript()?;
        Ok(Self {
            path,
            _lock: lock,
            state: Mutex::new(snapshot.data),
            poisoned: false.into(),
        })
    }
    fn write(&self, data: &Data) -> Result<(), RuntimeError> {
        let envelope = Envelope {
            version: VERSION,
            sha256: digest(data)?,
            data: data.clone(),
        };
        match super::super::store::atomic_write(&self.path, &envelope, MAX_BYTES) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.poisoned
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                Err(error)
            }
        }
    }
    fn guard(&self) -> Result<std::sync::MutexGuard<'_, Data>, RuntimeError> {
        if self.poisoned.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(invalid("cassette commit unknown; recorder poisoned"));
        }
        self.state
            .lock()
            .map_err(|_| invalid("recorder mutex poisoned"))
    }
    pub(super) fn begin(
        &self,
        boundary: Boundary,
        run_id: Option<&str>,
    ) -> Result<usize, RuntimeError> {
        let mut state = self.guard()?;
        if state.sealed.is_some() || state.entries.len() >= MAX_ENTRIES {
            return Err(invalid("sealed cassette or entry limit"));
        }
        if run_id.is_some_and(|id| id != state.contract.origin_run_id) {
            return Err(invalid("recording tool run context changed"));
        }
        let messages = state.transcript()?;
        validate_boundary(&state.contract, &messages, &boundary)?;
        let index = state.entries.len();
        let mut next = state.clone();
        next.entries.push(Entry {
            sequence: index,
            boundary,
            outcome: Outcome::Pending,
        });
        self.write(&next)?;
        *state = next;
        Ok(index)
    }
    pub(super) fn complete(&self, index: usize, outcome: Outcome) -> Result<(), RuntimeError> {
        let mut state = self.guard()?;
        if state.entries.len() != index + 1 || state.entries[index].outcome != Outcome::Pending {
            return Err(invalid("recording cursor changed"));
        }
        let mut next = state.clone();
        next.entries[index].outcome = outcome;
        self.write(&next)?;
        *state = next;
        Ok(())
    }
    pub(super) fn seal(&self, completed: &RunState) -> Result<(), RuntimeError> {
        let mut state = self.guard()?;
        if state.sealed.is_some() {
            return Err(invalid("sealed cassette is immutable"));
        }
        let mut next = state.clone();
        next.sealed = Some(completed.clone());
        next.validate(true)?;
        self.write(&next)?;
        *state = next;
        Ok(())
    }
    pub(super) fn snapshot(&self) -> Result<CassetteSnapshot, RuntimeError> {
        let state = self.guard()?.clone();
        state.validate(false)?;
        Ok(CassetteSnapshot {
            sha256: digest(&state)?,
            data: state,
        })
    }
}
pub(super) fn load(path: &Path) -> Result<CassetteSnapshot, RuntimeError> {
    let mut bytes = vec![];
    File::open(path)
        .map_err(super::super::store::storage)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(super::super::store::storage)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("cassette exceeds 16 MiB"));
    }
    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|_| invalid("malformed cassette"))?;
    if envelope.version != VERSION || envelope.sha256 != digest(&envelope.data)? {
        return Err(invalid("cassette version or digest mismatch"));
    }
    envelope.data.validate(false)?;
    Ok(CassetteSnapshot {
        data: envelope.data,
        sha256: envelope.sha256,
    })
}
