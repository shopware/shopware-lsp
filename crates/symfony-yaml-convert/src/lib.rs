//! Lossless conversion of Symfony `services.xml` and `routes.xml` files to
//! YAML, including multi-file import planning.

mod routes_yaml_convert;
mod services_yaml_convert;
mod services_yaml_model;
mod services_yaml_phpize;
mod services_yaml_plan;

pub use crate::routes_yaml_convert::{Routes, convert_routes_to_yaml, parse_routes_xml};
pub use crate::services_yaml_convert::{ConvertError, convert_container_to_yaml};
pub use crate::services_yaml_model::{Container, XmlAttr, parse_services_xml};
pub use crate::services_yaml_plan::{
    PlanError, ServicesXmlConversion, XmlConfigKind, plan_routes_xml_conversion,
    plan_services_xml_conversion,
};
