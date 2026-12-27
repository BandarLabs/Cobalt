//! How much of the stack of a thread is in use.
//!
//! Counting how deep things call each other says little about it, as some of
//! them take fifty times as much as others. The place of a local variable
//! tells it for all of them.

/// Where the stack stood when something began, and how far it may go from there.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    begun: usize,
    most: usize,
}
impl Room {
    pub fn new(most: usize) -> Room {
        Room {
            begun: here(),
            most,
        }
    }
    /// Whether so much is in use that nothing may go deeper.
    pub fn is_used_up(&self) -> bool {
        self.begun.abs_diff(here()) > self.most
    }
}
/// It has to be a call of its own, or the place would be that of any other
/// variable in whoever asks.
#[inline(never)]
fn here() -> usize {
    let mark = 0_u8;
    std::ptr::from_ref(std::hint::black_box(&mark)) as usize
}

#[cfg(test)]
mod tests {
    use crate::{Limits, Vm};

    /// Runs programs in a thread that has only so much.
    fn with_stack(kilobytes: usize, sources: Vec<String>) -> Vec<String> {
        let run = move || {
            let mut vm = Vm::new(Limits::default());
            let show = |s: &String| {
                let v = vm.eval_script(s, "a").unwrap_or_else(|e| e.0);
                let shown = vm.show(v);
                vm.run_jobs().expect("no job throws");
                shown
            };
            sources.iter().map(show).collect()
        };
        let thread = std::thread::Builder::new().stack_size(kilobytes << 10);
        thread
            .spawn(run)
            .expect("it starts")
            .join()
            .expect("it ends")
    }
    /// The steps jump to one another only in a program made for use, so
    /// `js-check long` runs the same there, and for longer.
    #[test]
    fn long_rounds_come_out_right_and_need_no_more_stack_than_short_ones() {
        let script = concat!("var N = 100000;", include_str!("long.js"));
        let last = "unfinished() ? 'some never ended' : failed.join('; ') || true";
        let all = with_stack(512, vec![script.into(), last.into()]);
        assert_eq!(all[1], "true");
    }
    #[test]
    fn programs_that_nest_as_deep_as_they_may_need_less_than_a_megabyte() {
        let deep = |a: &str, b: &str, c: &str| a.repeat(9000) + b + &c.repeat(9000);
        let tried = |s: String| format!("try {{ (0, eval)({s:?}) }} catch (e) {{ e.name }}");
        let last = "var deep = '[1].map(a => '.repeat(400) + '1' + ')'.repeat(400);";
        let sources = vec![
            tried("var a;".to_string() + &deep("a = ", "1", "")),
            tried("var a;".to_string() + &deep("a += ", "1", "")),
            tried(deep("2 ** ", "1", "")),
            tried(deep("null ?? ", "1", "")),
            tried(deep("1 ? 1 : ", "1", "")),
            tried(deep("[", "1", "]")),
            format!("{last} let n = 0; const f = () => {{ n++; [1].forEach(f) }};
                try {{ f() }} catch (e) {{ e.name + (n > 50) }}"),
            // What nests is read where hardly anything is left.
            format!("{last} let all = ''; const g = () => {{ try {{ [1].forEach(g) }} catch (e) {{ all ||= e.name }}
                try {{ (0, eval)(deep) }} catch (e) {{ }} }}; g(); all"),
        ];
        let all = with_stack(1000, sources);
        assert!(
            all[..6]
                .iter()
                .all(|s| s.contains("SyntaxError") || s.contains("RangeError")),
            "{all:?}"
        );
        assert!(
            all[6].contains("RangeErrortrue") && all[7].contains("RangeError"),
            "{all:?}"
        );
    }
}
