macro_rules! tr {
    ($ru:expr, $a:literal, $b:literal $(,)?) => {
        if $ru { $a } else { $b }
    };
}
macro_rules! tf {
    ($ru:expr, $a:literal, $b:literal, $arg:expr $(,)?) => {
        if $ru {
            format!($a, $arg)
        } else {
            format!($b, $arg)
        }
    };
}
pub mod diagnostics;
pub mod ports;
