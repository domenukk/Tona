//! Ergonomic declarative `vut!` UI DSL macro.
//!
//! Supports standard constructors (`Widget(args)`), associated constructors (`Surface::glass(3)`,
//! `Slider::bipolar("Gain")`, `UiButton::solid("Save")`), modifiers, `@slot(...)`, conditionals,
//! and dynamic `For(iter)` lists.

/// Helper macro to apply modifiers sequentially.
#[macro_export]
macro_rules! vut_mods {
    ($w:expr) => { $w };
    ($w:expr,) => { $w };

    // $key = $v
    ($w:expr, $k:ident = $v:expr, $($rest:tt)*) => {
        $crate::vut_mods!($w.$k($v), $($rest)*)
    };
    ($w:expr, $k:ident = $v:expr) => {
        $w.$k($v)
    };

    // @slot ( child_widget )
    ($w:expr, @$k:ident ( $($slot_val:tt)* ), $($rest:tt)*) => {
        $crate::vut_mods!($w.$k( $crate::vut!( $($slot_val)* ) ), $($rest)*)
    };
    ($w:expr, @$k:ident ( $($slot_val:tt)* )) => {
        $w.$k( $crate::vut!( $($slot_val)* ) )
    };

    // $key : $v
    ($w:expr, $k:ident : $v:expr, $($rest:tt)*) => {
        $crate::vut_mods!($w.$k($v), $($rest)*)
    };
    ($w:expr, $k:ident : $v:expr) => {
        $w.$k($v)
    };

    // $key ( $($args:expr),* )
    ($w:expr, $k:ident ( $($args:expr),* $(,)? ), $($rest:tt)*) => {
        $crate::vut_mods!($w.$k($($args),*), $($rest)*)
    };
    ($w:expr, $k:ident ( $($args:expr),* $(,)? ) ) => {
        $w.$k($($args),*)
    };

    // $key (no args)
    ($w:expr, $k:ident, $($rest:tt)*) => {
        $crate::vut_mods!($w.$k(), $($rest)*)
    };
    ($w:expr, $k:ident) => {
        $w.$k()
    };
}

/// Internal recursive list builder for `vut!` child arrays `[ ... ]`.
#[macro_export]
macro_rules! vut_nodes {
    () => { $crate::widget::Nil };

    // Inline `let` bindings scoped to subsequent sibling nodes.
    (let $id:ident : $ty:ty = $val:expr ; $($rest:tt)*) => {{
        let $id: $ty = $val;
        $crate::vut_nodes!($($rest)*)
    }};
    (let $pat:pat = $val:expr ; $($rest:tt)*) => {{
        let $pat = $val;
        $crate::vut_nodes!($($rest)*)
    }};

    // Inline `if ... { ... } else { ... }` / `if ... { ... }` (including `if let`).
    (if $($rest:tt)+) => {
        $crate::vut_nodes!(@if_cond [] $($rest)+)
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } else { $($b:tt)* } , $($rest:tt)+) => {
        $crate::widget::ChainTuple(
            if $($cond)+ {
                $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
            } else {
                $crate::widget::EitherTuple::Right($crate::vut_nodes!($($b)*))
            },
            $crate::vut_nodes!($($rest)+)
        )
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } else { $($b:tt)* } $(,)?) => {
        if $($cond)+ {
            $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
        } else {
            $crate::widget::EitherTuple::Right($crate::vut_nodes!($($b)*))
        }
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } else { $($b:tt)* } $($rest:tt)+) => {
        $crate::widget::ChainTuple(
            if $($cond)+ {
                $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
            } else {
                $crate::widget::EitherTuple::Right($crate::vut_nodes!($($b)*))
            },
            $crate::vut_nodes!($($rest)+)
        )
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } , $($rest:tt)+) => {
        $crate::widget::ChainTuple(
            if $($cond)+ {
                $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
            } else {
                $crate::widget::EitherTuple::Right($crate::widget::Nil)
            },
            $crate::vut_nodes!($($rest)+)
        )
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } $(,)?) => {
        if $($cond)+ {
            $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
        } else {
            $crate::widget::EitherTuple::Right($crate::widget::Nil)
        }
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } $($rest:tt)+) => {
        $crate::widget::ChainTuple(
            if $($cond)+ {
                $crate::widget::EitherTuple::Left($crate::vut_nodes!($($a)*))
            } else {
                $crate::widget::EitherTuple::Right($crate::widget::Nil)
            },
            $crate::vut_nodes!($($rest)+)
        )
    };
    (@if_cond [$($cond:tt)*] $t:tt $($rest:tt)+) => {
        $crate::vut_nodes!(@if_cond [$($cond)* $t] $($rest)+)
    };

    // Dynamic `For(iter)` splicing a homogeneous iterator anywhere inside a container's children.
    (For ( $iter:expr ) , $($rest:tt)*) => {
        $crate::widget::ChainTuple(
            $crate::widget::for_each($iter),
            $crate::vut_nodes!($($rest)*)
        )
    };
    (For ( $iter:expr ) $(,)?) => {
        $crate::widget::for_each($iter)
    };

    // Associated constructor variants: `Widget::ctor(args) { mods } [ children ]`
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) { $($mods)* } [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) { $($mods)* } [ $($children)* ]),
            $crate::widget::Nil
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) { $($mods)* }),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) { $($mods)* }),
            $crate::widget::Nil
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* ) [ $($children)* ]),
            $crate::widget::Nil
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* )),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget :: $ctor ( $($args),* )),
            $crate::widget::Nil
        )
    };

    // 1. Args, Mods, Children
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget ( $($args),* ) { $($mods)* } [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget ( $($args),* ) { $($mods)* } [ $($children)* ]),
            $crate::widget::Nil
        )
    };

    // 2. Args, Mods
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget ( $($args),* ) { $($mods)* }),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget ( $($args),* ) { $($mods)* }),
            $crate::widget::Nil
        )
    };

    // 3. Mods, Children
    ($widget:ident { $($mods:tt)* } [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget { $($mods)* } [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident { $($mods:tt)* } [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget { $($mods)* } [ $($children)* ]),
            $crate::widget::Nil
        )
    };

    // 4. Mods
    ($widget:ident { $($mods:tt)* } , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget { $($mods)* }),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident { $($mods:tt)* } $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget { $($mods)* }),
            $crate::widget::Nil
        )
    };

    // 5. Args, Children
    ($widget:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget($($args),*) [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget($($args),*) [ $($children)* ]),
            $crate::widget::Nil
        )
    };

    // 6. Only Args
    ($widget:ident ( $($args:expr),* $(,)? ) , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget($($args),*)),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident ( $($args:expr),* $(,)? ) $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget($($args),*)),
            $crate::widget::Nil
        )
    };

    // 7. Children
    ($widget:ident [ $($children:tt)* ] , $($rest:tt)*) => {
        $crate::widget::Cons(
            $crate::vut!($widget [ $($children)* ]),
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($widget:ident [ $($children:tt)* ] $(,)?) => {
        $crate::widget::Cons(
            $crate::vut!($widget [ $($children)* ]),
            $crate::widget::Nil
        )
    };

    // Fallback: Arbitrary Rust widget expression
    ($e:expr , $($rest:tt)*) => {
        $crate::widget::Cons(
            $e,
            $crate::vut_nodes!($($rest)*)
        )
    };
    ($e:expr $(,)?) => {
        $crate::widget::Cons(
            $e,
            $crate::widget::Nil
        )
    };
}

/// Ergonomic declarative UI macro expanding directly into Bevy ECS widget builders at compile time.
#[macro_export]
macro_rules! vut {
    // Inline `let` bindings before a root widget.
    (let $id:ident : $ty:ty = $val:expr ; $($rest:tt)+) => {{
        let $id: $ty = $val;
        $crate::vut!($($rest)+)
    }};
    (let $pat:pat = $val:expr ; $($rest:tt)+) => {{
        let $pat = $val;
        $crate::vut!($($rest)+)
    }};

    // Inline `if ... { ... } else { ... }` / `if ... { ... }` at root level.
    (if $($rest:tt)+) => {
        $crate::vut!(@if_cond [] $($rest)+)
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* } else { $($b:tt)* }) => {
        if $($cond)+ {
            $crate::widget::EitherWidget::Left($crate::vut!($($a)*))
        } else {
            $crate::widget::EitherWidget::Right($crate::vut!($($b)*))
        }
    };
    (@if_cond [$($cond:tt)+] { $($a:tt)* }) => {
        if $($cond)+ {
            $crate::widget::EitherWidget::Left($crate::vut!($($a)*))
        } else {
            $crate::widget::EitherWidget::Right($crate::widget::NilWidget)
        }
    };
    (@if_cond [$($cond:tt)*] $t:tt $($rest:tt)+) => {
        $crate::vut!(@if_cond [$($cond)* $t] $($rest)+)
    };

    // Conditionals
    (IfElse ( $cond:expr ) [ $($children:tt)* ]) => {
        $crate::IfElse::from_tuple($cond, $crate::vut_nodes!($($children)*))
    };
    (If ( $cond:expr ) [ $($children:tt)* ]) => {
        $crate::If::from_tuple($cond, $crate::vut_nodes!($($children)*))
    };

    // Dynamic list
    (For ( $iter:expr )) => {
        $crate::widget::for_each($iter)
    };

    // Naked child tuple
    ([ $($children:tt)* ]) => {
        $crate::vut_nodes!($($children)*)
    };

    // Associated constructors: `Surface::glass(3) { pad: 1.0 } [ ... ]`, `Slider::bipolar("Gain") { ... }`
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ]) => {
        $crate::vut_mods!(
            $widget::$ctor( $($args),* ).children( $crate::vut_nodes!($($children)*) ),
            $($mods)*
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* }) => {
        $crate::vut_mods!(
            $widget::$ctor( $($args),* ),
            $($mods)*
        )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ]) => {
        $widget::$ctor( $($args),* ).children( $crate::vut_nodes!($($children)*) )
    };
    ($widget:ident :: $ctor:ident ( $($args:expr),* $(,)? )) => {
        $widget::$ctor( $($args),* )
    };

    // 1. Args, Mods, Children
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* } [ $($children:tt)* ]) => {
        $crate::vut_mods!(
            $widget::new( $($args),* ).children( $crate::vut_nodes!($($children)*) ),
            $($mods)*
        )
    };

    // 2. Args, Mods
    ($widget:ident ( $($args:expr),* $(,)? ) { $($mods:tt)* }) => {
        $crate::vut_mods!(
            $widget::new( $($args),* ),
            $($mods)*
        )
    };

    // 3. Mods, Children
    ($widget:ident { $($mods:tt)* } [ $($children:tt)* ]) => {
        $crate::vut_mods!(
            $widget::new().children( $crate::vut_nodes!($($children)*) ),
            $($mods)*
        )
    };

    // 4. Mods
    ($widget:ident { $($mods:tt)* }) => {
        $crate::vut_mods!(
            $widget::new(),
            $($mods)*
        )
    };

    // 5. Args, Children
    ($widget:ident ( $($args:expr),* $(,)? ) [ $($children:tt)* ]) => {
        $widget::new( $($args),* )
            .children( $crate::vut_nodes!($($children)*) )
    };

    // 6. Only Args
    ($widget:ident ( $($args:expr),* $(,)? )) => {
        $widget::new( $($args),* )
    };

    // 7. Children
    ($widget:ident [ $($children:tt)* ]) => {
        $widget::new()
            .children( $crate::vut_nodes!($($children)*) )
    };

    // 8. Empty
    ($widget:ident) => {
        $widget::new()
    };
}
