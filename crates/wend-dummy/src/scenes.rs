//! The scenes. A new one is a type that implements `Scene` in a file of its own, listed here.

use crate::scene::Scene;

mod changes;
mod floats;
mod layers;
mod layout;
mod loading;
mod motion;
mod notifications;
mod open;
mod overview;
mod search;
mod spinner;
mod styles;

pub(crate) fn all() -> Vec<Box<dyn Scene>> {
    vec![
        Box::new(overview::Overview),
        Box::new(layout::LayoutScene::new()),
        Box::new(layers::Layers::new()),
        Box::new(floats::Floats::new()),
        Box::new(search::Search::new()),
        Box::new(open::Open::new()),
        Box::new(loading::LoadingScene::new()),
        Box::new(changes::Changes::new()),
        Box::new(motion::Motion::new()),
        Box::new(spinner::SpinnerScene::new()),
        Box::new(notifications::Notifications::new()),
        Box::new(styles::Styles),
    ]
}
