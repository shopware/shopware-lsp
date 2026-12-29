//! Shows an entity of a plugin to customers: its Store API routes and its
//! storefront pages, built the way Shopware builds its own.

mod owner;
mod release;
mod routing;
mod store_api;
mod storefront;

use std::collections::BTreeMap;

use serde::Deserialize;
use swlsp_rewrite::{Builder, DocumentPlan};
use swlsp_shopware_adminmodule::{Entity, EntityField, Kind};
use swlsp_shopware_entityschema::{self as entityschema, find_plugin_context};
use swlsp_shopware_entityschema::{
    DEFINITION_ENTITY, EntitySpec, FIELD_MANY_TO_MANY, FIELD_ONE_TO_MANY, FieldSpec, PluginContext,
};
use swlsp_textutil::lowercase_char;
use swlsp_uriutil::{file_uri, filepath};

use self::release::{Condition, Rule};
use super::shopware::{GeneratedFile, Scaffold};
use super::{Provider, Result, errorf, paths};

pub(super) const STORE_API_ROUTE: &str = "store-api-route";
pub(super) const STOREFRONT_PAGE: &str = "storefront-page";

/// The entity a scaffold is generated for and the names derived from it.
struct Target {
    plugin: PluginContext,
    spec: EntitySpec,
    entity: Entity,
    /// The directory and namespace of the definition.
    directory: String,
    namespace: String,
    /// What decides whether customers see a record.
    conditions: Vec<Condition>,
    /// The path to the customer a record belongs to.
    owner: Option<String>,
    /// The to-many associations with records that belong to a customer each,
    /// while a record itself does not.
    personal: Vec<String>,
    /// The to-many associations whose records have such conditions too.
    guarded: Vec<(String, Vec<Condition>)>,
}

impl Target {
    /// `BlogPost`
    fn class(&self) -> &str {
        &self.spec.class_name
    }

    /// `blogPost`
    fn property(&self) -> String {
        camel_case(self.class())
    }

    /// `acme-blog-post`
    fn route(&self) -> String {
        self.spec.entity_name.replace('_', "-")
    }

    fn field(&self, accept: impl Fn(&EntityField) -> bool) -> Option<&EntityField> {
        self.entity.fields.iter().find(|field| accept(field))
    }

    /// The route default that asks for a login.
    fn login(&self) -> String {
        if self.owner.is_some() {
            ", '_loginRequired' => true".to_owned()
        } else {
            String::new()
        }
    }

    /// The property that names a record.
    fn label(&self) -> Option<&EntityField> {
        ["name", "title", "label"]
            .into_iter()
            .find_map(|name| self.field(|field| field.name == name && field.kind == Kind::String))
            .or_else(|| self.field(|field| field.kind == Kind::String))
    }

    /// The association with the picture of a record.
    fn picture(&self) -> Option<&EntityField> {
        self.field(|field| field.kind == Kind::ManyToOne && field.target_entity == "media")
    }

    /// The day customers know a record by.
    fn date(&self) -> Option<&EntityField> {
        let is_date = |field: &EntityField| matches!(field.kind, Kind::Date | Kind::DateTime);
        self.field(|field| is_date(field) && release::is_publication(&field.name))
    }

    /// Whether customers may read a field.
    fn is_public(&self, field: &EntityField) -> bool {
        self.spec
            .fields
            .iter()
            .any(|spec| spec.property_name == field.name && api_aware(spec))
    }

    fn texts(&self) -> impl Iterator<Item = &EntityField> {
        self.entity
            .fields
            .iter()
            .filter(|field| field.kind == Kind::LongText && self.is_public(field))
    }

    /// The other fields with a value to print, apart from those the pages
    /// show elsewhere.
    fn values(&self) -> impl Iterator<Item = &EntityField> {
        let shown = [self.label(), self.date()].map(|field| field.map(|field| &field.name));
        self.entity.fields.iter().filter(move |field| {
            matches!(
                field.kind,
                Kind::String
                    | Kind::Int
                    | Kind::Float
                    | Kind::Bool
                    | Kind::Date
                    | Kind::DateTime
                    | Kind::Enum
            ) && !shown.contains(&Some(&field.name))
                && !self.is_flag(field)
        })
    }

    /// Whether a field is true for every record customers see.
    fn is_flag(&self, field: &EntityField) -> bool {
        self.conditions
            .iter()
            .any(|condition| condition.rule == Rule::Flag && condition.field == field.name)
    }

    fn facts(&self) -> impl Iterator<Item = &EntityField> {
        self.values().filter(|field| self.is_public(field))
    }

    /// The placeholders every template knows.
    fn placeholders(&self) -> BTreeMap<&'static str, String> {
        let or = |class: &str, fallback: &str| {
            if class.is_empty() { fallback } else { class }
                .trim_start_matches('\\')
                .to_owned()
        };
        const DAL: &str = "Shopware\\Core\\Framework\\DataAbstractionLayer";
        let entity = or(&self.spec.entity_class, &format!("{DAL}\\Entity"));
        let collection = or(
            &self.spec.collection_class,
            &format!("{DAL}\\EntityCollection"),
        );
        let short = |class: &str| class.rsplit('\\').next().unwrap_or(class).to_owned();
        let name = &self.spec.entity_name;
        BTreeMap::from([
            ("Class", self.class().to_owned()),
            ("property", self.property()),
            ("entity_name", name.clone()),
            ("route", self.route()),
            ("repository", camel_case(name) + "Repository"),
            ("Entity", short(&entity)),
            ("EntityClass", entity),
            ("Collection", short(&collection)),
            ("CollectionClass", collection),
            ("namespace", format!("{}\\SalesChannel", self.namespace)),
            (
                "plugin",
                self.plugin.base_namespace.trim_matches('\\').to_owned(),
            ),
            ("Bundle", short(&self.plugin.plugin_class)),
        ])
    }
}

/// `acme_blog_post` as `acmeBlogPost`, which is how Symfony derives the name
/// of an argument from the ID of a service.
fn camel_case(name: &str) -> String {
    let pascal = super::pascal_name(name);
    let mut characters = pascal.chars();
    characters
        .next()
        .map(|first| lowercase_char(first).to_string() + characters.as_str())
        .unwrap_or_default()
}

/// `template` with each `%name%` replaced. PHP code sorts its imports.
fn fill(template: &str, placeholders: &BTreeMap<&'static str, String>) -> String {
    let mut source = template.trim_start_matches('\n').to_owned();
    for (name, value) in placeholders {
        source = source.replace(&format!("%{name}%"), value);
    }
    if source.starts_with("<?php") {
        super::extension_point::sorted_imports(&source)
    } else {
        source
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Composer {
    require: BTreeMap<String, serde_json::Value>,
}

impl Provider {
    pub(super) fn entity_pages(&self, kind: &str, directory: &str, name: &str) -> Result<Scaffold> {
        let target = self.page_target(directory, name)?;
        let route_attribute = self.route_attribute();
        let mut scaffold = Scaffold::default();
        let mut notes = Vec::new();
        let mut routed = Vec::new();

        let api = store_api::files(&target, &route_attribute);
        let api_paths: Vec<String> = api.iter().map(|file| file.path.clone()).collect();
        let exists = |file: &GeneratedFile| std::path::Path::new(&file.path).exists();
        // A page reuses the routes the plugin already has.
        if kind == STORE_API_ROUTE || !api.iter().any(exists) {
            scaffold.primary.clone_from(&api[0].path);
            routed.push(routing::Import {
                kind: "store_api",
                file: api[0].path.clone(),
                pattern: "**/*Route.php",
            });
            scaffold.files.extend(api);
            notes.extend(hidden_fields(&target));
        }
        if kind == STOREFRONT_PAGE {
            let (files, controller) = storefront::files(&target, &route_attribute);
            routed.push(routing::Import {
                kind: "storefront",
                file: controller.clone(),
                pattern: "**/*Controller.php",
            });
            scaffold.files.extend(files);
            scaffold.primary = controller;
            match storefront_requirement(&target.plugin)? {
                Requirement::Present => {}
                Requirement::Added(document) => scaffold.documents.push(*document),
                Requirement::Missing => notes.push(
                    "The pages need the Storefront: add shopware/storefront to \"require\" in the composer.json of the plugin."
                        .to_owned(),
                ),
            }
        }
        match routing::plan(&target.plugin, &routed)? {
            routing::Change::None => {}
            routing::Change::Create(file) => scaffold.files.push(file),
            routing::Change::Edit(document) => scaffold.documents.push(*document),
        }
        if !loads_services(&target.plugin) {
            notes.push(format!(
                "No service configuration of the plugin loads its classes by namespace. Register the new classes with autowire and autoconfigure, for example with a resource for {}\\.",
                target.plugin.base_namespace.trim_matches('\\')
            ));
        }
        if let Some(path) = &target.owner {
            notes.push(format!(
                "{} belongs to a customer ({path}): the routes and pages need a login and only return the records of the customer who is logged in. If everyone may read them, as with reviews, remove the login and this filter from both routes, and the login from the controller.",
                target.spec.entity_name
            ));
        }
        if !target.personal.is_empty() {
            notes.push(format!(
                "The routes never return {}, whose records belong to one customer each. Call this for their entity to show customers their own.",
                target.personal.join(", ")
            ));
        }
        if target.conditions.is_empty() && target.owner.is_none() {
            notes.push(format!(
                "Every {} is public: no field like active, publishedAt or validUntil says otherwise.",
                target.spec.entity_name
            ));
        } else if !target.conditions.is_empty() {
            // Routes the plugin already has are its own.
            let routes = if scaffold
                .files
                .iter()
                .any(|file| api_paths.contains(&file.path))
            {
                "The routes return a record only if"
            } else {
                "The existing routes were kept; they should return a record only if"
            };
            notes.push(format!(
                "{routes} {}.",
                release::sentence(&target.conditions)
            ));
        }
        let undecided = release::undecided(&target.spec);
        if !undecided.is_empty() {
            notes.push(format!(
                "The routes do not look at {}. If one of them decides what customers may see, add a filter to both routes.",
                undecided.join(", ")
            ));
        }
        for (association, conditions) in &target.guarded {
            notes.push(format!(
                "The routes return {association} only if {}. Through other entities customers can read all of them once the association is ApiAware.",
                release::sentence(conditions)
            ));
        }
        if kind == STOREFRONT_PAGE {
            notes.extend(private(&target));
            notes.extend(not_shown(&target));
            notes.push("The title and the field labels of the pages are English in the de-DE snippet file too; translate them.".to_owned());
        }
        scaffold.notes = notes;
        Ok(scaffold)
    }

    fn page_target(&self, directory: &str, name: &str) -> Result<Target> {
        let plugin = find_plugin_context(&self.root, directory)?;
        let entities = self
            .entities
            .as_ref()
            .ok_or_else(|| errorf!("the entity index is unavailable"))?;
        let definitions = match entities.scan(&plugin.root, None) {
            Ok((_, definitions)) => definitions,
            Err(entityschema::Error::IndexNotReady) => {
                return Err(errorf!("the workspace is still being indexed, try again"));
            }
            Err(error) => return Err(error.into()),
        };
        let is_entity = |spec: &EntitySpec| {
            (spec.definition_kind.is_empty() || spec.definition_kind == DEFINITION_ENTITY)
                && !spec.entity_name.is_empty()
        };
        let Some(definition) = definitions
            .iter()
            .find(|definition| is_entity(&definition.spec) && definition.spec.entity_name == name)
        else {
            let known: Vec<&str> = definitions
                .iter()
                .filter(|definition| is_entity(&definition.spec))
                .map(|definition| definition.spec.entity_name.as_str())
                .collect();
            let known = if known.is_empty() {
                "defines no entity".to_owned()
            } else {
                format!("defines {}", known.join(", "))
            };
            return Err(errorf!(
                "the name of this scaffold is an entity of the plugin; {name:?} is not one, the plugin {known}"
            ));
        };
        let spec = definition.spec.clone();
        let namespace = spec
            .definition_class
            .trim_start_matches('\\')
            .rsplit_once('\\')
            .map_or_else(
                || spec.namespace.clone(),
                |(namespace, _)| namespace.to_owned(),
            );
        let all: Vec<&EntitySpec> = definitions
            .iter()
            .map(|definition| &definition.spec)
            .collect();
        let owner = owner::path(&spec, &all);
        let mut personal = Vec::new();
        let mut guarded = Vec::new();
        for field in &spec.fields {
            if ![FIELD_ONE_TO_MANY, FIELD_MANY_TO_MANY].contains(&field.kind.as_str()) {
                continue;
            }
            let class = field.target_definition_class.trim_start_matches('\\');
            let Some(target) = all
                .iter()
                .find(|target| target.definition_class.trim_start_matches('\\') == class)
            else {
                continue;
            };
            let name = field.property_name.clone();
            if owner.is_none() && owner::required_path(target, &all).is_some() {
                personal.push(name);
                continue;
            }
            let conditions = release::conditions(target);
            if !conditions.is_empty() {
                guarded.push((name, conditions));
            }
        }
        Ok(Target {
            conditions: release::conditions(&spec),
            guarded,
            owner,
            personal,
            entity: Entity::from_spec(&spec, &()),
            directory: paths::dir(&definition.path),
            namespace,
            spec,
            plugin,
        })
    }

    /// The class of `#[Route]`, which had another name before Symfony 6.4.
    fn route_attribute(&self) -> String {
        const ATTRIBUTE: &str = "Symfony\\Component\\Routing\\Attribute\\Route";
        const ANNOTATION: &str = "Symfony\\Component\\Routing\\Annotation\\Route";
        let old = self.php.as_ref().is_some_and(|php| {
            php.find_class(ATTRIBUTE).is_none() && php.find_class(ANNOTATION).is_some()
        });
        if old { ANNOTATION } else { ATTRIBUTE }.to_owned()
    }
}

enum Requirement {
    Present,
    Added(Box<DocumentPlan>),
    /// It has to be added by hand.
    Missing,
}

/// Requires the Storefront next to the core, in the same version.
fn storefront_requirement(plugin: &PluginContext) -> Result<Requirement> {
    let path = paths::join(&[&plugin.root, "composer.json"]);
    let Some(source) = paths::read_file(&path)? else {
        return Ok(Requirement::Missing);
    };
    let Ok(composer) = serde_json::from_str::<Composer>(&source) else {
        return Ok(Requirement::Missing);
    };
    if composer.require.contains_key("shopware/storefront") {
        return Ok(Requirement::Present);
    }
    let Some(version) = composer
        .require
        .get("shopware/core")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(Requirement::Missing);
    };
    let line = |package: &str| format!("\"{package}\": {}", serde_json::Value::from(version));
    let core = line("shopware/core");
    let mut found = source.match_indices(&core);
    let (Some((offset, _)), None) = (found.next(), found.next()) else {
        return Ok(Requirement::Missing);
    };
    let head = &source[..offset];
    let indent = &head[head.rfind('\n').map_or(0, |at| at + 1)..];
    let separator = if indent.trim().is_empty() {
        format!(",\n{indent}")
    } else {
        ", ".to_owned()
    };
    let mut builder = Builder::new(&source);
    builder.insert(
        (offset + core.len()) as u32,
        format!("{separator}{}", line("shopware/storefront")),
    )?;
    let edits = builder.finish()?;
    Ok(Requirement::Added(Box::new(DocumentPlan::new(
        file_uri(&path),
        None,
        source,
        edits,
    ))))
}

/// The fields the pages do not print because customers may not read them.
fn private(target: &Target) -> Option<String> {
    let names: Vec<&str> = target
        .entity
        .fields
        .iter()
        .filter(|field| field.kind == Kind::LongText)
        .chain(target.values())
        .filter(|field| !target.is_public(field))
        .map(|field| field.name.as_str())
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "The pages do not print {}: they are not ApiAware. For those that customers may read, set apiAware and print them in the templates.",
            names.join(", ")
        )
    })
}

/// The associations the pages do not show.
fn not_shown(target: &Target) -> Option<String> {
    let picture = target.picture().map(|field| field.name.as_str());
    let names: Vec<&str> = target
        .entity
        .fields
        .iter()
        .filter(|field| {
            matches!(
                field.kind,
                Kind::ManyToOne | Kind::ManyToMany | Kind::OneToMany
            )
        })
        .map(|field| field.name.as_str())
        .filter(|name| Some(*name) != picture)
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "The pages do not show {}. To show one, load it with $criteria->addAssociation() in the page loader and print it in the template.",
            names.join(", ")
        )
    })
}

fn api_aware(field: &FieldSpec) -> bool {
    let own = match field.translation_api_aware {
        Some(facade) if field.translated => facade,
        _ => field.api_aware,
    };
    own || field.association_api_aware
}

/// The Store API leaves out every field without the `ApiAware` flag.
fn hidden_fields(target: &Target) -> Option<String> {
    let hidden: Vec<&str> = target
        .spec
        .fields
        .iter()
        .filter(|field| !api_aware(field))
        .map(|field| field.property_name.as_str())
        .filter(|name| !name.is_empty() && *name != "translations")
        .collect();
    (!hidden.is_empty()).then(|| {
        format!(
            "The Store API leaves out fields without the ApiAware flag: {}. Set apiAware, or associationApiAware for an association, on those that customers may read.",
            hidden.join(", ")
        )
    })
}

/// Whether a service configuration of the plugin registers classes by their
/// namespace.
fn loads_services(plugin: &PluginContext) -> bool {
    let config = filepath::join(&[plugin.source_root.as_str(), "Resources", "config"]);
    configurations(&config, "services")
        .iter()
        .any(|(_, source)| {
            source.contains("resource:")
                || source.contains("resource=")
                || source.contains("->load(")
        })
}

/// The path and source of each `<name>.<extension>` in `directory` and of
/// the files in its subdirectory `<name>`.
fn configurations(directory: &str, name: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for directory in [directory.to_owned(), filepath::join(&[directory, name])] {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some((stem, extension)) = file.rsplit_once('.') else {
                continue;
            };
            let named = directory.ends_with(name) || stem == name;
            if !named || !matches!(extension, "yaml" | "yml" | "php" | "xml") {
                continue;
            }
            if let Ok(source) = std::fs::read_to_string(entry.path()) {
                found.push((filepath::join(&[directory.as_str(), file.as_str()]), source));
            }
        }
    }
    found.sort();
    found
}
