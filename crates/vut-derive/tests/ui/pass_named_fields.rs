use vut_derive::VutWidget;

#[derive(Debug, VutWidget)]
struct MyWidget {
    label: String,
}

fn main() {
    let _w = MyWidget::new("hello");
}
