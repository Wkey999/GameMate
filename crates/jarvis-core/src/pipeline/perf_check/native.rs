use super::*;
use std::ptr::{null, null_mut};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME},
    System::{Performance::*, SystemInformation::*, Threading::*},
};

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

fn system() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // GetSystemTimes only covers the caller's group on machines with multiple groups.
    unsafe {
        if GetActiveProcessorGroupCount() != 1
            || GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0
        {
            return None;
        }
    }
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

type Processes = BTreeMap<(u32, u64), u64>;
fn processes(cancelled: &impl Fn() -> bool) -> Option<Processes> {
    let list = crate::watcher::enumerate_processes();
    if list.is_empty()
        || matches!(
            crate::watcher::classify_processes(&list, true).game_status,
            GameAttachStatus::PausedForPvp { .. }
        )
    {
        return None;
    }
    let mut times = Processes::new();
    for (pid, _) in list {
        if cancelled() {
            return None;
        }
        if pid == 0 {
            continue;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                continue;
            }
            let [mut created, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
            let ok = GetProcessTimes(h, &mut created, &mut end, &mut kernel, &mut user);
            CloseHandle(h);
            if ok != 0 {
                times.insert((pid, ticks(created)), ticks(kernel) + ticks(user));
            }
        }
    }
    Some(times)
}

struct Query(PDH_HQUERY);
impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.0);
        }
    }
}
impl Query {
    fn open() -> Option<Self> {
        let mut h = null_mut();
        if unsafe { PdhOpenQueryW(null(), 0, &mut h) } != 0 {
            return None;
        }
        Some(Self(h))
    }
    fn counter(&self, path: &str) -> Option<PDH_HCOUNTER> {
        let wide: Vec<_> = path.encode_utf16().chain([0]).collect();
        let mut h = null_mut();
        (unsafe { PdhAddEnglishCounterW(self.0, wide.as_ptr(), 0, &mut h) } == 0).then_some(h)
    }
    fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.0) == 0 }
    }
    fn values(&self, h: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
        let Some(h) = h else { return vec![] };
        let (mut bytes, mut count) = (0, 0);
        // PDH returns an array followed by UTF-16 names inside the same buffer.
        unsafe {
            if PdhGetFormattedCounterArrayW(h, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut())
                != PDH_MORE_DATA
                || bytes == 0
                || bytes > 8 * 1024 * 1024
            {
                return vec![];
            }
            let mut buf = vec![0u64; (bytes as usize).div_ceil(8)];
            let ptr = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(h, PDH_FMT_DOUBLE, &mut bytes, &mut count, ptr) != 0
                || count as usize
                    > std::mem::size_of_val(buf.as_slice())
                        / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()
            {
                return vec![];
            }
            std::slice::from_raw_parts(ptr, count as usize)
                .iter()
                .filter_map(|item| {
                    if item.FmtValue.CStatus > 1 || item.szName.is_null() {
                        return None;
                    }
                    let v = item.FmtValue.Anonymous.doubleValue;
                    if !v.is_finite() || v < 0. {
                        return None;
                    }
                    Some((
                        windows::core::PCWSTR(item.szName)
                            .to_string()
                            .ok()?
                            .to_ascii_lowercase(),
                        v,
                    ))
                })
                .collect()
        }
    }
}

// Sum PID instances only within one physical engine, then select each adapter's busiest engine.
fn gpu(sample: &mut Sample, loads: Vec<(String, f64)>, usage: Vec<(String, f64)>) {
    let mut sums = BTreeMap::new();
    for (name, n) in loads {
        let Some((_, suffix)) = name.split_once("luid_") else {
            continue;
        };
        let Some((card, engine)) = suffix.split_once("_eng_") else {
            continue;
        };
        let Some(id) = engine.split('_').next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        *sums.entry((card.to_owned(), id)).or_insert(0.) += n;
    }
    for ((key, _), sum) in sums {
        let card = sample.cards.entry(key).or_default();
        card.busy = Some(card.busy.unwrap_or(0.).max(sum.min(100.)));
    }
    for (name, n) in usage {
        if let Some(key) = name.strip_prefix("luid_") {
            sample.cards.entry(key.into()).or_default().used = Some(n as u64);
        }
    }
}
fn capacities(sample: &mut Sample) {
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return;
        };
        for i in 0..32 {
            let Ok(adapter) = factory.EnumAdapters1(i) else {
                break;
            };
            let Ok(d) = adapter.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            // A linked adapter can cover several physical GPUs. Never attribute its total to one node.
            let prefix = format!(
                "0x{:08x}_0x{:08x}_phys_",
                d.AdapterLuid.HighPart, d.AdapterLuid.LowPart
            );
            let key = format!("{prefix}0");
            if sample
                .cards
                .keys()
                .any(|k| k.starts_with(&prefix) && k != &key)
            {
                continue;
            }
            sample.cards.entry(key).or_default().capacity = Some(d.DedicatedVideoMemory as u64);
        }
    }
}
pub(super) fn read(cancelled: impl Fn() -> bool) -> Option<Sample> {
    let first = processes(&cancelled)?;
    let start = system();
    let query = Query::open();
    let loads = query
        .as_ref()
        .and_then(|q| q.counter(r"\GPU Engine(*)\Utilization Percentage"));
    let usage = query
        .as_ref()
        .and_then(|q| q.counter(r"\GPU Adapter Memory(*)\Dedicated Usage"));
    let primed = query.as_ref().is_some_and(Query::collect);
    if cancelled() {
        return None;
    }
    std::thread::sleep(Duration::from_millis(400));
    if cancelled() {
        return None;
    }
    let last = processes(&cancelled)?;
    let mut sample = Sample::default();
    if let Some(((idle, total), (idle2, total2))) = start.zip(system()) {
        let delta = total2.saturating_sub(total);
        sample.cpu = idle2
            .checked_sub(idle)
            .and_then(|n| delta.checked_sub(n))
            .and_then(|n| percent(n, delta));
        sample.top = last
            .into_iter()
            .filter_map(|(key, n)| {
                let share = percent(n.checked_sub(*first.get(&key)?)?, delta)?;
                (share >= 5.).then_some((key.0, share))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
    }
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0
        && mem.ullTotalPhys > 0
        && mem.ullAvailPhys <= mem.ullTotalPhys
    {
        sample.memory = Some((mem.ullTotalPhys - mem.ullAvailPhys, mem.ullTotalPhys));
    }
    if let Some(q) = query.filter(|q| primed && q.collect()) {
        gpu(&mut sample, q.values(loads), q.values(usage));
    }
    if !cancelled() {
        capacities(&mut sample);
    }
    Some(sample)
}

#[test]
fn engines_are_separate() {
    let mut sample = Sample::default();
    gpu(
        &mut sample,
        vec![
            ("pid_1_luid_a_phys_0_eng_1".into(), 50.),
            ("pid_2_luid_a_phys_0_eng_1".into(), 15.),
            ("pid_1_luid_a_phys_0_eng_2".into(), 60.),
            ("pid_3_luid_b_phys_0_eng_1".into(), 99.),
        ],
        vec![("luid_b_phys_0".into(), 123.)],
    );
    assert_eq!(sample.cards["a_phys_0"].busy, Some(65.));
    assert_eq!(sample.cards["b_phys_0"].busy, Some(99.));
    assert_eq!(sample.cards["b_phys_0"].used, Some(123));
}

#[test]
#[ignore = "explicit local read-only check"]
fn local_ranges() {
    let s = read(|| false).unwrap();
    assert!(
        s.cpu
            .into_iter()
            .chain(s.cards.values().filter_map(|c| c.busy))
            .all(|n| (0.0..=100.).contains(&n))
    );
    println!(
        "CPU={} RAM={} cards={} engine={} dedicated={} paired={}",
        s.cpu.is_some(),
        s.memory.is_some(),
        s.cards.len(),
        s.cards.values().any(|c| c.busy.is_some()),
        s.cards.values().any(|c| c.used.is_some()),
        s.cards.values().any(|c| c.used.zip(c.capacity).is_some())
    );
}
