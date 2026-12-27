//! Doing the same to several things at the same time, which each have to be all there is to what is
//! done to them.

use std::num::NonZero;
use std::panic::resume_unwind;
use std::thread;

/// Does this to all of them, with as many at a time as the processor can. What comes of them is in the
/// same order.
pub fn each<T: Send, R: Send>(all: Vec<T>, work: impl Fn(T) -> R + Sync) -> Vec<R> {
    if all.len() < 2 {
        return all.into_iter().map(work).collect();
    }
    let at_once = thread::available_parallelism().map_or(1, NonZero::get);
    let mut all = all.into_iter();
    let mut done = Vec::new();
    while !all.as_slice().is_empty() {
        let some: Vec<_> = all.by_ref().take(at_once).collect();
        done.extend(thread::scope(|scope| {
            let threads = some.into_iter().map(|one| scope.spawn(|| work(one)));
            let threads: Vec<_> = threads.collect();
            let done = threads.into_iter().map(|thread| {
                let done = thread.join();
                done.unwrap_or_else(|panic| resume_unwind(panic))
            });
            done.collect::<Vec<_>>()
        }));
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_of_them_is_in_the_order_that_they_were_in() {
        for count in [0, 1, 2, 100] {
            let done = each((0..count).collect(), |number| number * 2);
            assert_eq!(
                done,
                (0..count).map(|number| number * 2).collect::<Vec<_>>()
            );
        }
    }
}
