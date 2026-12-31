//! What the controllers of Admin API routes answer, as TypeScript types for
//! the Administration.
//!
//! A controller declares `Response` or `JsonResponse`, so the type comes from
//! its `return` statements: `new JsonResponse($data)` answers what `$data`
//! holds, and the response factory answers the entity it is given.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use swlsp_admin::{ApiResponseBody, api_route_is_requested};
use swlsp_parser_php::{query, syntax::*};
use swlsp_php::PhpIndex;
use swlsp_php_inference::DocumentTypeExt;
use swlsp_php_semantic::{Document, Flags, Snapshot, Symbol, SymbolKind, Visibility};
use swlsp_php_types::{Kind, Type};
use swlsp_shopware_dal::Index;
use swlsp_symfony::{Route, RouteIndexer};
use swlsp_syntax::SyntaxNode;

/// How many classes are followed into each other.
const MAX_CLASSES: usize = 4;
/// How many methods of the controller a response is followed through.
const MAX_METHODS: usize = 3;

/// What `json_encode()` makes of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Json {
    Unknown,
    Null,
    /// `string`, `number`, `boolean`
    Scalar(&'static str),
    /// The fields, and whether each can be missing.
    Object(BTreeMap<String, (Json, bool)>),
    /// `array<string, T>`
    Map(Box<Json>),
    List(Box<Json>),
    /// The entity with this name.
    Entity(String),
    Union(Vec<Json>),
}

impl Json {
    fn or(self, other: Json) -> Json {
        use Json::*;
        match (self, other) {
            (left, right) if left == right => left,
            // An open type offers what is known of it.
            (Unknown, known @ (Object(_) | List(_) | Entity(_) | Map(_)))
            | (known @ (Object(_) | List(_) | Entity(_) | Map(_)), Unknown) => known,
            (Unknown, _) | (_, Unknown) => Unknown,
            (Object(mut left), Object(right)) => {
                for (name, (_, optional)) in &mut left {
                    *optional |= !right.contains_key(name);
                }
                for (name, (type_, optional)) in right {
                    let merged = match left.remove(&name) {
                        Some((known, missing)) => (known.or(type_), missing || optional),
                        None => (type_, true),
                    };
                    left.insert(name, merged);
                }
                Object(left)
            }
            (List(left), List(right)) => List(Box::new(left.or(*right))),
            (Map(left), Map(right)) => Map(Box::new(left.or(*right))),
            // PHP cannot tell an empty list from an empty object.
            (List(item), known @ (Object(_) | Map(_)))
            | (known @ (Object(_) | Map(_)), List(item))
                if *item == Unknown =>
            {
                known
            }
            (Union(mut left), right) => {
                let right = match right {
                    Union(right) => right,
                    right => vec![right],
                };
                for type_ in right {
                    if !left.contains(&type_) {
                        left.push(type_);
                    }
                }
                Union(left)
            }
            (left, right @ Union(_)) => Union(vec![left]).or(right),
            (left, right) => Union(vec![left, right]),
        }
    }

    fn typescript(&self) -> String {
        match self {
            Json::Unknown => "unknown".to_owned(),
            Json::Null => "null".to_owned(),
            Json::Scalar(name) => (*name).to_owned(),
            Json::Entity(name) => format!("Entity<'{name}'>"),
            Json::List(item) => format!("Array<{}>", item.typescript()),
            Json::Map(item) => format!("Record<string, {}>", item.typescript()),
            Json::Union(types) => {
                let types: Vec<String> = types.iter().map(Json::typescript).collect();
                types.join(" | ")
            }
            Json::Object(fields) => {
                let mut result = "{ ".to_owned();
                for (name, (type_, optional)) in fields {
                    let identifier = !name.starts_with(|c: char| c.is_ascii_digit())
                        && name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'));
                    if identifier {
                        result.push_str(name);
                    } else {
                        result.push_str(&format!("'{name}'"));
                    }
                    result.push_str(if *optional { "?: " } else { ": " });
                    result.push_str(&type_.typescript());
                    result.push_str("; ");
                }
                // Subscribers and decorators can add fields.
                result.push_str("[key: string]: unknown }");
                result
            }
        }
    }
}

/// What one `return` of a controller answers.
enum Answer {
    /// Nothing, or an error, which rejects the promise.
    None,
    Json(Json),
    JsonApi(Json),
}

type Bodies = HashMap<(String, String), Option<ApiResponseBody>>;

#[derive(Default)]
struct Entities {
    /// The entity names by definition, entity and collection class.
    definitions: HashMap<String, String>,
    entities: HashMap<String, String>,
    collections: HashMap<String, String>,
}

pub(crate) struct AdminApiResponses {
    php: PhpIndex,
    routes: Arc<RouteIndexer>,
    dal: Arc<Index>,
    entities: Mutex<Option<(u64, Arc<Entities>)>>,
    /// The bodies known at one state of the indexes.
    bodies: Mutex<([u64; 3], Bodies)>,
}

impl AdminApiResponses {
    pub(crate) fn new(php: PhpIndex, routes: Arc<RouteIndexer>, dal: Arc<Index>) -> Self {
        Self {
            php,
            routes,
            dal,
            entities: Mutex::default(),
            bodies: Mutex::default(),
        }
    }

    fn entities(&self) -> swlsp_store::Result<Arc<Entities>> {
        let mut cache = self.entities.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = self.dal.revision();
        if let Some((cached, entities)) = cache.as_ref()
            && *cached == revision
        {
            return Ok(entities.clone());
        }
        let mut entities = Entities::default();
        for definition in self.dal.extended_definitions()? {
            if definition.name.is_empty() {
                continue;
            }
            for (names, class) in [
                (&mut entities.definitions, &definition.fully_qualified_class),
                (&mut entities.entities, &definition.entity_class),
                (&mut entities.collections, &definition.collection_class),
            ] {
                if !class.is_empty() {
                    names.insert(class_key(class), definition.name.clone());
                }
            }
        }
        let entities = Arc::new(entities);
        *cache = Some((revision, entities.clone()));
        Ok(entities)
    }

    /// The route `verb` requests to `path` reach, when it is only one.
    fn route(&self, verb: &str, path: &str) -> swlsp_store::Result<Option<Route>> {
        let routes = self.routes.get_routes_view()?;
        let mut candidates: Vec<&Route> = routes
            .iter()
            .filter(|route| {
                api_route_is_requested(&route.path, path)
                    && (route.methods.is_empty()
                        || route
                            .methods
                            .iter()
                            .any(|method| method.eq_ignore_ascii_case(verb)))
            })
            .collect();
        // The one that says most of the path: `/api/_action/order/{id}`
        // answers `/api/_action/order/state` as well.
        // One that needs no defaults for missing parts comes first.
        let parts = path.trim_matches('/').split('/').count();
        let fit = |route: &&Route| {
            let segments: Vec<&str> = route.path.trim_matches('/').split('/').collect();
            let literals = segments.iter().filter(|segment| !segment.contains('{'));
            (literals.count(), segments.len() == parts)
        };
        let best = candidates.iter().map(fit).max();
        candidates.retain(|route| Some(fit(route)) == best);
        candidates.dedup_by(|left, right| left.controller == right.controller);
        Ok(match candidates.as_slice() {
            [route] => Some((*route).clone()),
            _ => None,
        })
    }

    fn body(&self, verb: &str, path: &str) -> swlsp_store::Result<Option<ApiResponseBody>> {
        let Some(route) = self.route(verb, path)? else {
            return Ok(None);
        };
        let (class, method) = match route.controller.split_once("::") {
            Some((class, method)) => (class, method),
            None => (route.controller.as_str(), "__invoke"),
        };
        let snapshot = self.php.semantic_snapshot();
        let Some(method) = self
            .php
            .find_methods(class.trim_start_matches('\\'), method)
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let Some(MethodSource {
            document,
            declaration,
        }) = method_source(&self.php, &method)
        else {
            return Ok(None);
        };
        let entities = self.entities()?;
        let controller = Controller {
            document,
            values: Values {
                php: &self.php,
                snapshot: &snapshot,
                entities: &entities,
            },
        };
        let mut answers = Vec::new();
        controller.answers(&declaration, MAX_METHODS, &mut answers);
        let mut result: Option<Json> = None;
        let mut json_api = false;
        for answer in answers {
            let json = match answer {
                Answer::None => continue,
                Answer::Json(json) => json,
                Answer::JsonApi(json) => {
                    json_api = true;
                    json
                }
            };
            result = Some(match result {
                Some(known) => known.or(json),
                None => json,
            });
        }
        Ok(result.map(|json| ApiResponseBody {
            type_: match json {
                Json::Unknown => String::new(),
                json => json.typescript(),
            },
            json_api,
            file_path: method.path.to_string(),
        }))
    }
}

impl swlsp_admin::ApiResponses for AdminApiResponses {
    /// Only the routes: with every PHP change, each save of a PHP file would
    /// drop the components of the Administration.
    fn revision(&self) -> u64 {
        self.routes.revision()
    }

    fn response(&self, verb: &str, path: &str) -> swlsp_store::Result<Option<ApiResponseBody>> {
        let state = [
            self.php.revision(),
            self.routes.revision(),
            self.dal.revision(),
        ];
        let key = (verb.to_owned(), path.to_owned());
        {
            let mut bodies = self.bodies.lock().unwrap_or_else(PoisonError::into_inner);
            if bodies.0 != state {
                *bodies = (state, Bodies::new());
            }
            if let Some(known) = bodies.1.get(&key) {
                return Ok(known.clone());
            }
        }
        let body = self.body(verb, path)?;
        let mut bodies = self.bodies.lock().unwrap_or_else(PoisonError::into_inner);
        if bodies.0 == state {
            bodies.1.insert(key, body.clone());
        }
        Ok(body)
    }
}

/// A method with the analyzed file it is in.
struct MethodSource {
    document: Document,
    declaration: SyntaxNode,
}

fn method_source(php: &PhpIndex, method: &Symbol) -> Option<MethodSource> {
    let source = std::fs::read_to_string(method.path.as_str()).ok()?;
    let tree = swlsp_parser_php::parse(&source);
    let root = tree.root();
    let declaration = query::nodes(&root, &[PHP_METHOD_DECLARATION])
        .into_iter()
        .find(|node| {
            node.text_range().contains_range(method.selection_range)
                && query::method_name(node) == method.name.as_str()
        })?;
    Some(MethodSource {
        document: php.analyze_document(method.path.as_str(), 0, &root, &source),
        declaration,
    })
}

/// The values the `return` statements of `method` give.
fn returned_values(method: &SyntaxNode) -> impl Iterator<Item = Option<SyntaxNode>> + '_ {
    query::nodes(method, &[PHP_RETURN_STATEMENT])
        .into_iter()
        .filter(move |statement| query::function_like_at(statement).as_ref() == Some(method))
        .map(|statement| statement.children().next())
}

fn class_key(class: &str) -> String {
    class.trim_start_matches('\\').to_lowercase()
}

struct Controller<'a> {
    document: Document,
    values: Values<'a>,
}

impl Controller<'_> {
    fn answers(&self, method: &SyntaxNode, depth: usize, result: &mut Vec<Answer>) {
        for value in returned_values(method) {
            match value {
                Some(value) => self.expression_answers(&value, method, depth, result),
                None => result.push(Answer::None),
            }
        }
    }

    fn expression_answers(
        &self,
        expression: &SyntaxNode,
        method: &SyntaxNode,
        depth: usize,
        result: &mut Vec<Answer>,
    ) {
        match expression.kind() {
            PHP_PARENTHESIZED => {
                if let Some(inner) = expression.children().next() {
                    self.expression_answers(&inner, method, depth, result);
                }
            }
            PHP_TERNARY_EXPRESSION => {
                for branch in expression.children().skip(1) {
                    self.expression_answers(&branch, method, depth, result);
                }
            }
            PHP_OBJECT_CREATION => result.push(self.created_answer(expression)),
            PHP_VARIABLE => self.variable_answers(expression, method, depth, result),
            PHP_MEMBER_CALL | PHP_SCOPED_CALL => {
                let receiver = query::call_receiver(expression)
                    .map(|receiver| query::node_text(&receiver).trim().to_owned())
                    .unwrap_or_default();
                let own = matches!(receiver.as_str(), "$this" | "self" | "static");
                let name = query::call_method_name(expression);
                match name.as_str() {
                    "json" if own => result.push(self.encoded_answer(expression)),
                    "createDetailResponse" => result.push(self.entity_answer(expression, false)),
                    "createListingResponse" => result.push(self.entity_answer(expression, true)),
                    // `204 No Content` with a `Location`
                    "createRedirectResponse" => result.push(Answer::None),
                    _ => {
                        let called = (own && depth > 0)
                            .then(|| query::class_at(method))
                            .flatten()
                            .and_then(|class| {
                                query::methods(&class)
                                    .into_iter()
                                    .find(|method| query::method_name(method) == name)
                            });
                        match called {
                            Some(called) => self.answers(&called, depth - 1, result),
                            None => result.push(Answer::Json(Json::Unknown)),
                        }
                    }
                }
            }
            _ => result.push(Answer::Json(Json::Unknown)),
        }
    }

    /// `$response = new JsonResponse($data); …; return $response;`
    fn variable_answers(
        &self,
        variable: &SyntaxNode,
        method: &SyntaxNode,
        depth: usize,
        result: &mut Vec<Answer>,
    ) {
        let name = query::variable_name(variable);
        let changed = query::calls(method, &[]).iter().any(|call| {
            matches!(
                query::call_method_name(call).as_str(),
                "setData" | "setJson" | "setContent"
            )
        });
        let values: Vec<SyntaxNode> = query::nodes(method, &[PHP_ASSIGNMENT_EXPRESSION])
            .into_iter()
            .filter(|assignment| {
                assignment.children().next().is_some_and(|target| {
                    target.kind() == PHP_VARIABLE && query::variable_name(&target) == name
                })
            })
            .filter_map(|assignment| assignment.children().last())
            .filter(|value| value.kind() != PHP_VARIABLE)
            .collect();
        if changed || values.is_empty() {
            result.push(Answer::Json(Json::Unknown));
            return;
        }
        for value in values {
            self.expression_answers(&value, method, depth, result);
        }
    }

    fn argument(&self, call: &SyntaxNode, index: usize, name: &str) -> Option<SyntaxNode> {
        let position = query::arguments(call)
            .position(|argument| query::argument_name(&argument) == name)
            .or_else(|| {
                query::argument(call, index)
                    .filter(|argument| argument.kind() == PHP_ARGUMENT)
                    .map(|_| index)
            })?;
        query::argument_expression(call, position)
    }

    /// The answer of a call taking the data and the status.
    fn encoded_answer(&self, call: &SyntaxNode) -> Answer {
        if self.is_error(call) {
            return Answer::None;
        }
        let Some(data) = self.argument(call, 0, "data") else {
            return Answer::None;
        };
        // `new JsonResponse($text, 200, [], true)` sends the text as it is.
        let encoded = self
            .argument(call, 3, "json")
            .is_some_and(|flag| query::node_text(&flag).trim() != "false");
        let json = if encoded {
            self.encoded(&data)
        } else {
            self.values.json(&self.document.type_of(&data).ty)
        };
        match json {
            Json::Null => Answer::None,
            json => Answer::Json(json),
        }
    }

    /// What the text `content` holds, when it is `json_encode($data)`.
    fn encoded(&self, content: &SyntaxNode) -> Json {
        let encodes = content.kind() == PHP_FUNCTION_CALL
            && query::call_name(content).trim_start_matches('\\') == "json_encode";
        encodes
            .then(|| query::argument_expression(content, 0))
            .flatten()
            .map_or(Json::Unknown, |data| {
                self.values.json(&self.document.type_of(&data).ty)
            })
    }

    /// Whether the status rejects the promise of the request.
    fn is_error(&self, call: &SyntaxNode) -> bool {
        self.argument(call, 1, "status").is_some_and(|status| {
            let type_ = self.document.type_of(&status).ty;
            type_.kind() == Kind::LiteralInt
                && type_.name().parse::<u32>().is_ok_and(|code| code >= 400)
        })
    }

    fn created_answer(&self, creation: &SyntaxNode) -> Answer {
        let class = query::object_class_name(creation);
        let class = class.rsplit('\\').next().unwrap_or_default();
        if class == "JsonResponse" {
            return self.encoded_answer(creation);
        }
        if class != "Response" {
            return Answer::Json(Json::Unknown);
        }
        if self.is_error(creation) {
            return Answer::None;
        }
        let Some(content) = self.argument(creation, 0, "content") else {
            return Answer::None;
        };
        if matches!(query::node_text(&content).trim(), "''" | "\"\"" | "null") {
            return Answer::None;
        }
        Answer::Json(self.encoded(&content))
    }

    /// The answer of `createDetailResponse($criteria, $entity, $definition, …)`
    /// and `createListingResponse($criteria, $result, $definition, …)`.
    fn entity_answer(&self, call: &SyntaxNode, listing: bool) -> Answer {
        let values = &self.values;
        let class = |index: usize, name: &str| {
            let argument = self.argument(call, index, name)?;
            Some(class_key(
                without_null(&self.document.type_of(&argument).ty).name(),
            ))
        };
        let entity = class(2, "definition")
            .and_then(|class| values.entities.definitions.get(&class))
            .or_else(|| class(1, "entity").and_then(|class| values.entities.entities.get(&class)));
        let Some(entity) = entity else {
            return Answer::JsonApi(Json::Unknown);
        };
        let entity = Json::Entity(entity.clone());
        let data = if listing {
            Json::List(Box::new(entity))
        } else {
            entity
        };
        Answer::JsonApi(Json::Object(BTreeMap::from([(
            "data".to_owned(),
            (data, false),
        )])))
    }
}

fn without_null(type_: &Type) -> Type {
    if type_.kind() != Kind::Union {
        return type_.clone();
    }
    Type::union(
        type_
            .arguments()
            .iter()
            .filter(|part| part.kind() != Kind::Null)
            .cloned(),
    )
}

struct Values<'a> {
    php: &'a PhpIndex,
    snapshot: &'a Snapshot,
    entities: &'a Entities,
}

impl Values<'_> {
    fn json(&self, type_: &Type) -> Json {
        self.value(type_, &mut Vec::new())
    }

    /// What `json_encode()` makes of a `type_`, found in the objects of
    /// these `classes`.
    fn value(&self, type_: &Type, classes: &mut Vec<String>) -> Json {
        match type_.kind() {
            Kind::Null | Kind::Void => Json::Null,
            Kind::Bool | Kind::True | Kind::False => Json::Scalar("boolean"),
            Kind::Int | Kind::Float | Kind::LiteralInt | Kind::LiteralFloat => {
                Json::Scalar("number")
            }
            Kind::String | Kind::LiteralString | Kind::ClassString => Json::Scalar("string"),
            Kind::ArrayKey => Json::Scalar("string").or(Json::Scalar("number")),
            Kind::List | Kind::NonEmptyList => {
                Json::List(Box::new(self.value(&type_.argument(0), classes)))
            }
            Kind::Array | Kind::NonEmptyArray => {
                let value =
                    |classes: &mut Vec<String>| Box::new(self.value(&type_.argument(1), classes));
                let key = type_.argument(0);
                match key.kind() {
                    Kind::String | Kind::LiteralString | Kind::ClassString => {
                        Json::Map(value(classes))
                    }
                    // `int|string` is only written where there are names.
                    Kind::Union => Json::Map(value(classes)),
                    Kind::Int => Json::List(value(classes)),
                    // `T[]` is a list or an object.
                    _ => Json::Unknown,
                }
            }
            Kind::ArrayShape | Kind::ObjectShape => self.shape(type_, classes),
            Kind::Union => type_
                .arguments()
                .iter()
                .map(|part| self.value(part, classes))
                .reduce(Json::or)
                .unwrap_or(Json::Unknown),
            Kind::Object if !type_.name().is_empty() => self.object(type_, classes),
            _ => Json::Unknown,
        }
    }

    fn shape(&self, type_: &Type, classes: &mut Vec<String>) -> Json {
        let fields = type_.fields();
        let list = type_.kind() == Kind::ArrayShape
            && (0..fields.len())
                .all(|index| fields.iter().any(|field| *field.name == *index.to_string()));
        if list {
            let item = fields
                .iter()
                .map(|field| self.value(&field.ty, classes))
                .reduce(Json::or);
            return Json::List(Box::new(item.unwrap_or(Json::Unknown)));
        }
        Json::Object(
            fields
                .iter()
                .map(|field| {
                    let value = self.value(&field.ty, classes);
                    (field.name.to_string(), (value, field.optional))
                })
                .collect(),
        )
    }

    fn object(&self, type_: &Type, classes: &mut Vec<String>) -> Json {
        let key = class_key(type_.name());
        if let Some(entity) = self.entities.entities.get(&key) {
            return Json::Entity(entity.clone());
        }
        if let Some(entity) = self.entities.collections.get(&key) {
            return Json::List(Box::new(Json::Entity(entity.clone())));
        }
        // Any struct can be meant, such as an extension of another one.
        if key == "shopware\\core\\framework\\struct\\struct" {
            return Json::Unknown;
        }
        if classes.len() >= MAX_CLASSES || classes.contains(&key) {
            return Json::Unknown;
        }
        let Some(class) = self.snapshot.classes(type_.name()).into_iter().next() else {
            return Json::Unknown;
        };
        // Shopware formats dates of its structs; elsewhere they are objects.
        if self
            .snapshot
            .is_subtype_of(type_.name(), "DateTimeInterface")
        {
            return Json::Unknown;
        }
        classes.push(key);
        let result = self.class(&class, type_, classes);
        classes.pop();
        result
    }

    fn class(&self, class: &Symbol, type_: &Type, classes: &mut Vec<String>) -> Json {
        if class.kind == SymbolKind::Enum {
            return self.backed_enum(class);
        }
        let members = swlsp_php_resolver::MemberResolver::new(self.snapshot);
        let serializer = members.methods(type_, "jsonSerialize").into_iter().next();
        let Some(serializer) = serializer else {
            return self.properties(&members, type_, false, classes);
        };
        let declaring = self
            .snapshot
            .symbol(serializer.symbol.container.as_str())
            .map(|class| class.fully_qualified.to_string())
            .unwrap_or_default();
        match declaring.trim_start_matches('\\') {
            // `get_object_vars($this)`
            "Shopware\\Core\\Framework\\Struct\\JsonSerializableTrait" => {
                self.properties(&members, type_, true, classes)
            }
            "Shopware\\Core\\Framework\\Struct\\Collection" => {
                let item = members.methods(type_, "first").into_iter().next();
                Json::List(Box::new(item.map_or(Json::Unknown, |first| {
                    self.value(&without_null(&first.symbol.return_type), classes)
                })))
            }
            _ => match self.value(&serializer.symbol.return_type, classes) {
                Json::Unknown => self.returned(&serializer.symbol, classes),
                json => json,
            },
        }
    }

    /// What a method declared as `array` returns.
    fn returned(&self, method: &Symbol, classes: &mut Vec<String>) -> Json {
        let Some(source) = method_source(self.php, method) else {
            return Json::Unknown;
        };
        returned_values(&source.declaration)
            .map(|value| {
                value.map_or(Json::Null, |value| {
                    self.value(&source.document.type_of(&value).ty, classes)
                })
            })
            .reduce(Json::or)
            .unwrap_or(Json::Unknown)
    }

    fn backed_enum(&self, class: &Symbol) -> Json {
        self.snapshot
            .members_of(class.id.as_str())
            .iter()
            .find_map(Symbol::enum_backing)
            .map_or(Json::Unknown, |value| self.value(value, &mut Vec::new()))
    }

    /// An object with the properties of a class: the public ones, or all but
    /// the private ones.
    fn properties(
        &self,
        members: &swlsp_php_resolver::MemberResolver<'_>,
        type_: &Type,
        protected: bool,
        classes: &mut Vec<String>,
    ) -> Json {
        let mut fields = BTreeMap::new();
        for member in members.all(type_) {
            let symbol = &member.symbol;
            let encoded = symbol.kind == SymbolKind::Property
                && !symbol.flags.has(Flags::STATIC)
                && !symbol.flags.has(Flags::SYNTHETIC)
                && (symbol.visibility == Visibility::Public
                    || protected && symbol.visibility == Visibility::Protected);
            if encoded {
                let name = symbol.name.trim_start_matches('$').to_owned();
                let value = match self.is_date(&member.ty) {
                    true if protected => self.date(&member.ty),
                    _ => self.value(&member.ty, classes),
                };
                fields.insert(name, (value, false));
            }
        }
        if fields.is_empty() {
            return Json::Unknown;
        }
        Json::Object(fields)
    }

    /// Structs encode their dates as text.
    fn date(&self, type_: &Type) -> Json {
        let nullable = type_.kind() == Kind::Union;
        let text = Json::Scalar("string");
        if nullable { text.or(Json::Null) } else { text }
    }

    fn is_date(&self, type_: &Type) -> bool {
        let name = without_null(type_).name().to_owned();
        !name.is_empty() && self.snapshot.is_subtype_of(&name, "DateTimeInterface")
    }
}
