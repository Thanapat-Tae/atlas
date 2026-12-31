use super::*;

#[derive(Default)]
struct Memory {
    run: Option<Vec<u16>>,
    owned: Option<Vec<u16>>,
    writes: Vec<Field>,
    fail: Option<Field>,
}
impl Store for Memory {
    fn read(&self, field: Field) -> Result<Option<Vec<u16>>, ()> {
        Ok(match field {
            Field::Run => self.run.clone(),
            Field::Owned => self.owned.clone(),
            Field::Tray => None,
        })
    }
    fn write(&mut self, field: Field, value: Option<&[u16]>) -> Result<(), ()> {
        self.writes.push(field);
        if self.fail == Some(field) {
            return Err(());
        }
        match field {
            Field::Run => self.run = value.map(Vec::from),
            Field::Owned => self.owned = value.map(Vec::from),
            Field::Tray => unreachable!(),
        }
        Ok(())
    }
}

#[test]
fn consent_quotes_utf16_and_requires_explicit_repair() {
    let mut store = Memory::default();
    let first = command(r"C:\Apps ไทย\Atlas.exe".as_ref()).unwrap();
    let moved = command(r"D:\新 位置\Atlas.exe".as_ref()).unwrap();
    assert_eq!(
        String::from_utf16(&first).unwrap(),
        "\"C:\\Apps ไทย\\Atlas.exe\"\0"
    );
    assert_eq!(inspect(&store, &first), Startup::Off);
    assert!(store.writes.is_empty());
    consent(&mut store, &first, true).unwrap();
    assert_eq!(inspect(&store, &first), Startup::On);
    assert_eq!(inspect(&store, &moved), Startup::Moved);
    assert_eq!(store.run.as_ref(), Some(&first));
    consent(&mut store, &moved, true).unwrap();
    assert_eq!(inspect(&store, &moved), Startup::On);
    assert!(consent(&mut store, &[], true).is_err());
    assert_eq!(inspect(&store, &[]), Startup::Moved);
    // A newly unsupported path must never block opt-out.
    consent(&mut store, &[], false).unwrap();
    assert!(store.run.is_none() && store.owned.is_none());
}

#[test]
fn preserve_foreign_and_surface_failed_writes() {
    let mut store = Memory {
        fail: Some(Field::Run),
        ..Default::default()
    };
    let exe = command(r"C:\Atlas.exe".as_ref()).unwrap();
    assert!(consent(&mut store, &exe, true).is_err());
    assert_eq!(inspect(&store, &exe), Startup::Off);
    store.run = Some(vec![1, 2, 0]);
    store.fail = None;
    assert_eq!(inspect(&store, &exe), Startup::Blocked);
    assert!(consent(&mut store, &exe, false).is_err());
    assert!(consent(&mut store, &exe, true).is_err());
    assert_eq!(store.run, Some(vec![1, 2, 0]));
    assert!(command(r#"D:\x"oops.exe"#.as_ref()).is_err());
    assert!(command("x.exe".as_ref()).is_err());
}

#[test]
fn residence_requires_verified_idle_and_a_working_icon() {
    for ready in [true, false] {
        for chosen in [true, false] {
            for icon in [true, false] {
                assert_eq!(
                    can_hide(ready, chosen, icon, false),
                    ready && chosen && icon
                );
                assert!(!can_hide(ready, chosen, icon, true));
            }
        }
    }
}

#[test]
fn launch_races_recovery_and_no_fallback_duplicate() {
    use Attempt::*;
    for (seq, result) in [
        (vec![Busy, Busy, Shown], Ok(false)),
        (vec![Busy, Primary], Ok(true)),
        (vec![Busy; MAX_TRIES], Err(())),
        (vec![Failed], Err(())),
    ] {
        let mut steps = seq.into_iter();
        assert_eq!(elect(|| steps.next().unwrap()), result);
        assert!(steps.next().is_none());
    }
}
