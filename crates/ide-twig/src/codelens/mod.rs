//! Code lenses of the twig domain.

mod block_collision;
mod related_navigation;
mod twig;
mod twig_component_related;

pub use related_navigation::RelatedNavigationCodeLensProvider;
pub use twig::TwigCodeLensProvider;
pub use twig_component_related::TwigComponentRelatedCodeLensProvider;

#[cfg(test)]
mod tests;
