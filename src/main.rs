use rust_exchange::types;

fn main() {
    let cmd = types::Command::Place {
        user: types::UserId("user_1".into()),
        side: types::Side::Buy,
        price: types::Price(3330),
        qty: types::Qty(1500),
    };

    println!("{cmd:?}");
}
