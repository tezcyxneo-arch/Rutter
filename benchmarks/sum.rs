fn calculate(n: i64) -> i64 {
    let mut x: i64 = 1;
    for _ in 0..n {
        x = (x * 1664525 + 1013904223) % 1000000007;
    }
    x
}

fn main() {
    println!("{}", calculate(1_000_000));
}
