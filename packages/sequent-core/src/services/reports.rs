// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{anyhow, Context as ContextAnyhow, Result};
use chrono::{DateTime, Utc};
use handlebars::{
    handlebars_helper, BlockParamHolder, Context, Handlebars, Helper,
    HelperDef, HelperResult, JsonValue, Output, RenderContext, RenderError,
    RenderErrorReason, Renderable, ScopedJson,
};
use handlebars_chrono::HandlebarsChronoDateTime;
use num_format::{Locale, ToFormattedString};
use serde_json::{json, to_string, Map, Value};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use tracing::{info, instrument, warn};

#[path = "reports_time_zones.rs"]
mod time_zones;
pub use time_zones::{
    copy_template_time_variables, format_in_zone, is_invalid_timezone_text,
    normalize_placeholders, template_time_variables, DateTimeZoneStyle,
    TimeZoneTexts, DATE_TIME_ZONE_KEY, DEFAULT_TEMPLATE_DATE_TIME_FORMAT,
    ELECTION_EVENT_TIMEZONE_VAR, ELECTION_TIMEZONE_VAR,
    TIMEZONE_COMBINED_TEXTS, TIMEZONE_TEXTS_VAR, VOTER_DATE_TIME_ZONE_KEY,
};
use time_zones::{
    DateTimeZoneHelper, TemplateTimeContext, TimeZoneTextHelper, ZoneText,
};

fn get_registry<'reg>(variables_map: &Map<String, Value>) -> Handlebars<'reg> {
    let time_context =
        Arc::new(TemplateTimeContext::from_variables(variables_map));
    let mut reg = Handlebars::new();
    reg.set_strict_mode(false);
    reg.register_helper(
        "sanitize_html",
        helper_wrapper_or(Box::new(sanitize_html), String::from("-")),
    );
    reg.register_helper(
        "format_u64",
        helper_wrapper_or(Box::new(format_u64), String::from("-")),
    );
    reg.register_helper(
        "format_percentage",
        helper_wrapper_or(Box::new(format_percentage), String::from("-")),
    );
    reg.register_helper(
        "format_percentage_one",
        helper_wrapper_or(Box::new(format_percentage_one), String::from("-")),
    );
    reg.register_helper(
        "format_dec_percentage",
        helper_wrapper_or(Box::new(format_dec_percentage), String::from("-")),
    );
    reg.register_helper(
        "format_date",
        helper_wrapper_or(Box::new(format_date), String::from("-")),
    );
    reg.register_helper(
        "let",
        helper_wrapper_or(Box::new(let_helper), String::from("-")),
    );
    reg.register_helper(
        "expr",
        helper_wrapper_or(Box::new(expr_helper), String::from("-")),
    );
    reg.register_helper(
        "datetime",
        helper_wrapper_or(
            Box::new(HandlebarsChronoDateTime),
            String::from("-"),
        ),
    );
    reg.register_helper(
        "inc",
        helper_wrapper_or(Box::new(inc), String::from("-")),
    );
    reg.register_helper(
        "inc2",
        helper_wrapper_or(Box::new(inc2), String::from("-")),
    );
    reg.register_helper("to_json", helper_wrapper(Box::new(to_json)));
    reg.register_helper("url_encode", helper_wrapper(Box::new(url_encode)));
    reg.register_helper(
        "parse_i64",
        helper_wrapper_or(Box::new(parse_i64), String::from("-")),
    );
    reg.register_helper(
        "divide",
        helper_wrapper_or(Box::new(divide), String::from("-")),
    );
    reg.register_helper(
        "multiply",
        helper_wrapper_or(Box::new(multiply), String::from("-")),
    );
    reg.register_helper(
        "sum",
        helper_wrapper_or(Box::new(sum), String::from("-")),
    );
    reg.register_helper(
        "modulo",
        helper_wrapper_or(Box::new(modulo), String::from("-")),
    );
    reg.register_helper("next", Box::new(next));
    reg.register_helper("eq", Box::new(eq));
    reg.register_helper("is_some", Box::new(is_some));
    reg.register_helper(
        "datetime_zone",
        helper_wrapper_or(
            Box::new(DateTimeZoneHelper(time_context.clone())),
            String::from("-"),
        ),
    );
    reg.register_helper(
        "timezone_label",
        helper_wrapper_or(
            Box::new(TimeZoneTextHelper(time_context.clone(), ZoneText::Label)),
            String::from("-"),
        ),
    );
    reg.register_helper(
        "timezone_name",
        helper_wrapper_or(
            Box::new(TimeZoneTextHelper(time_context, ZoneText::Name)),
            String::from("-"),
        ),
    );
    reg.register_helper("concat", Box::new(concat));
    reg.register_helper("format_pattern", Box::new(format_pattern));
    reg.register_helper("upper", Box::new(upper));
    reg
}

#[instrument(skip_all, err)]
pub fn render_template_text(
    template: &str,
    variables_map: Map<String, Value>,
) -> Result<String, RenderError> {
    let reg = get_registry(&variables_map);

    // render handlebars template
    reg.render_template(template, &json!(variables_map))
}

#[instrument(skip_all, err)]
pub fn render_template(
    template_name: &str,
    template_map: HashMap<String, String>,
    variables_map: Map<String, Value>,
) -> Result<String, RenderError> {
    let mut reg = get_registry(&variables_map);

    for (name, file) in template_map {
        reg.register_template_string(&name, &file)?;
    }

    // render handlebars template
    reg.render(template_name, &json!(variables_map))
}

/// Templates compiled once into a registry, for callers that render the same
/// templates many times. Rendering gives the same text as [`render_template`]
/// and [`render_template_text`], without rebuilding the registry and
/// recompiling the templates on every call.
pub struct CompiledTemplates {
    registry: Handlebars<'static>,
}

impl CompiledTemplates {
    /// Compiles the templates for renders in one time zone:
    /// `datetime_zone`, `timezone_label` and `timezone_name` print with the
    /// timezone variables ([`template_time_variables`]) in `time_variables`,
    /// which have to be the ones of the variables rendered with later.
    pub fn new<'a>(
        templates: impl IntoIterator<Item = (&'a str, &'a str)>,
        time_variables: &Map<String, Value>,
    ) -> Result<Self, RenderError> {
        let mut registry = get_registry(time_variables);
        for (name, template) in templates {
            registry.register_template_string(name, template)?;
        }
        Ok(Self { registry })
    }

    #[instrument(skip_all, err)]
    pub fn render(
        &self,
        template_name: &str,
        variables_map: &Map<String, Value>,
    ) -> Result<String, RenderError> {
        self.registry.render(template_name, variables_map)
    }

    /// Renders like [`CompiledTemplates::render`], from variables that are
    /// already a template context, so that they are not copied again.
    #[instrument(skip_all, err)]
    pub fn render_variables(
        &self,
        template_name: &str,
        variables: &TemplateVariables,
    ) -> Result<String, RenderError> {
        self.registry
            .render_with_context(template_name, &variables.context)
    }
}

/// Template variables taken as a template context without copying them.
/// [`CompiledTemplates::render`] copies its variables into a new context on
/// every call, which for a report over thousands of contests is hundreds of
/// megabytes.
pub struct TemplateVariables {
    context: Context,
}

impl TemplateVariables {
    pub fn new(variables: Map<String, Value>) -> Self {
        Self {
            context: Context::from(Value::Object(variables)),
        }
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.context.data().get(name)
    }

    /// Sets one variable, without copying the others.
    pub fn insert(&mut self, name: &str, value: Value) {
        if let Value::Object(variables) = self.context.data_mut() {
            variables.insert(name.to_string(), value);
        }
    }
}

/// Fills each `placeholder` in `pattern` with the next character of `value`
/// and copies every other pattern character as is. Returns `None` unless
/// `value` has exactly one character per placeholder.
pub fn fill_pattern(
    mut value: impl Iterator<Item = char>,
    pattern: &str,
    placeholder: char,
) -> Option<String> {
    let mut formatted = String::with_capacity(pattern.len());
    for token in pattern.chars() {
        if token == placeholder {
            formatted.push(value.next()?);
        } else {
            formatted.push(token);
        }
    }
    value.next().is_none().then_some(formatted)
}

/// The trimmed text of a scalar template value, or `None` when the value is
/// missing, null, blank or not a scalar.
fn template_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Null | Value::Array(_) | Value::Object(_) => return None,
    };
    (!text.is_empty()).then_some(text)
}

fn collect_template_text(value: &Value, parts: &mut Vec<String>) {
    match value {
        Value::Array(items) => items
            .iter()
            .for_each(|item| collect_template_text(item, parts)),
        _ => parts.extend(template_text(value)),
    }
}

// Typed parameters would make these helpers fail on a missing value, so they
// read their raw arguments and never return an error.
handlebars_helper!(concat: |*args, **kwargs| {
    let separator = kwargs
        .get("sep")
        .and_then(|separator| separator.as_str())
        .unwrap_or(" ");
    let mut parts = Vec::new();
    for value in args {
        collect_template_text(value, &mut parts);
    }
    parts.join(separator).trim().to_string()
});

handlebars_helper!(format_pattern: |*args| {
    let value = args
        .first()
        .and_then(|value| template_text(value))
        .unwrap_or_default();
    let pattern = args
        .get(1)
        .and_then(|pattern| pattern.as_str())
        .unwrap_or_default();
    fill_pattern(
        value.chars().filter(|character| !character.is_whitespace()),
        pattern,
        '#',
    )
    .unwrap_or(value)
});

handlebars_helper!(upper: |*args| {
    args.first()
        .and_then(|value| template_text(value))
        .unwrap_or_default()
        .to_uppercase()
});

pub fn helper_wrapper_or<'a>(
    func: Box<dyn HelperDef + Send + Sync + 'a>,
    or_val: String,
) -> Box<dyn HelperDef + Send + Sync + 'a> {
    struct WrapperHelper<'a> {
        func: Box<dyn HelperDef + Send + Sync + 'a>,
        or_val: String,
    }

    impl<'a> HelperDef for WrapperHelper<'a> {
        fn call<'reg: 'rc, 'rc>(
            &self,
            helper: &Helper<'rc>,
            handlebars: &'reg Handlebars<'reg>,
            context: &'rc Context,
            render_context: &mut RenderContext<'reg, 'rc>,
            out: &mut dyn Output,
        ) -> HelperResult {
            match self.func.call(
                helper,
                handlebars,
                context,
                render_context,
                out,
            ) {
                Ok(val) => Ok(val),
                Err(err) => {
                    warn!(
                        "Error calling helper name={name:?} with params={params:?}, hash={hash:?}, returning or_val={or_val:?}: {err:?}. Ignoring it..",
                        name=helper.name(),
                        params=helper.params(),
                        hash=helper.hash(),
                        or_val=self.or_val,
                    );
                    out.write(&self.or_val)?;
                    Ok(())
                }
            }
        }
    }

    Box::new(WrapperHelper { func, or_val })
}

pub fn helper_wrapper<'a>(
    func: Box<dyn HelperDef + Send + Sync + 'a>,
) -> Box<dyn HelperDef + Send + Sync + 'a> {
    struct WrapperHelper<'a> {
        func: Box<dyn HelperDef + Send + Sync + 'a>,
    }

    impl<'a> HelperDef for WrapperHelper<'a> {
        fn call<'reg: 'rc, 'rc>(
            &self,
            helper: &Helper<'rc>,
            handlebars: &'reg Handlebars<'reg>,
            context: &'rc Context,
            render_context: &mut RenderContext<'reg, 'rc>,
            out: &mut dyn Output,
        ) -> HelperResult {
            match self.func.call(
                helper,
                handlebars,
                context,
                render_context,
                out,
            ) {
                Ok(val) => Ok(val),
                Err(err) => {
                    warn!(
                        "Error calling helper name={name:?} with params={params:?}, hash={hash:?}: {err:?}",
                        name=helper.name(),
                        params=helper.params(),
                        hash=helper.hash()
                    );
                    Err(err)
                }
            }
        }
    }

    Box::new(WrapperHelper { func })
}

pub fn expr_helper<'reg, 'rc>(
    h: &Helper<'rc>,
    _r: &'reg Handlebars<'reg>,
    _ctx: &'rc Context,
    rc: &mut RenderContext<'reg, 'rc>,
    out: &mut dyn Output,
) -> Result<(), RenderError> {
    let value = h
        .param(0)
        .as_ref()
        .map(|v| v.value().to_owned())
        .ok_or_else(|| RenderErrorReason::ParamNotFoundForIndex("expr", 0))?;

    let str_val = match value {
        Value::String(content) => content,
        Value::Null => String::from("-"),
        _ => value.to_string(),
    };

    // Write the value to the output
    out.write(&str_val)?;

    Ok(())
}

pub fn let_helper<'reg, 'rc>(
    h: &Helper<'rc>,
    _r: &'reg Handlebars<'reg>,
    _ctx: &'rc Context,
    rc: &mut RenderContext<'reg, 'rc>,
    _out: &mut dyn Output,
) -> Result<(), RenderError> {
    let name_param = h
        .param(0)
        .ok_or_else(|| RenderErrorReason::ParamNotFoundForIndex("let", 0))?;

    let Some(Value::String(name_constant)) =
        name_param.try_get_constant_value()
    else {
        return Err(RenderErrorReason::ParamTypeMismatchForName(
            "let",
            "0".to_string(),
            "constant string".to_string(),
        )
        .into());
    };

    let value = h
        .param(1)
        .as_ref()
        .map(|v| v.value().to_owned())
        .ok_or_else(|| RenderErrorReason::ParamNotFoundForIndex("let", 2))?;

    let block = rc.block_mut().unwrap();

    block.set_block_param(name_constant, BlockParamHolder::Value(value));

    Ok(())
}

pub fn sanitize_html(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let param = helper
        .param(0)
        .and_then(|v| v.value().as_str())
        .unwrap_or("");

    let tags: HashSet<&str> =
        ["strong", "em", "b", "i", "br"].iter().cloned().collect();

    let mut builder = ammonia::Builder::default();
    let builder = builder.tags(tags);
    let cleaned = builder.clean(param).to_string();

    out.write(&cleaned)?;

    Ok(())
}

/// Percent-encodes a string for use as one dynamic URL query value.
pub fn url_encode(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let value = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("url_encode", 0))?
        .value()
        .as_str()
        .ok_or_else(|| {
            RenderErrorReason::ParamTypeMismatchForName(
                "url_encode",
                "0".to_string(),
                "string".to_string(),
            )
        })?;

    out.write(urlencoding::encode(value).as_ref())?;
    Ok(())
}

fn parse_u64_value(value: &JsonValue) -> Result<u64, RenderError> {
    match value {
        JsonValue::Number(n) => n.as_u64().ok_or_else(|| {
            RenderError::new(format!(
                "Expected u64 but got invalid number: {n}"
            ))
        }),
        JsonValue::String(s) => s.parse::<u64>().map_err(|_| {
            RenderError::new(format!("Failed to parse '{}' as u64", s))
        }),
        _ => Err(RenderError::new(
            "Expected u64 or a string representing an u64",
        )),
    }
}

pub fn format_u64(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let unformatted_val = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("format_u64", 0))?
        .value();
    let unformatted_number: u64 = parse_u64_value(unformatted_val)?;

    let formatted_number = unformatted_number.to_formatted_string(&Locale::en);
    out.write(&formatted_number)?;

    Ok(())
}

fn parse_f64_value(value: &JsonValue) -> Result<f64, RenderError> {
    match value {
        JsonValue::Number(n) => n.as_f64().ok_or_else(|| {
            RenderError::new(format!(
                "Expected f64 but got invalid number: {n}"
            ))
        }),
        JsonValue::String(s) => s.parse::<f64>().map_err(|_| {
            RenderError::new(format!("Failed to parse '{}' as f64", s))
        }),
        _ => Err(RenderError::new(
            "Expected f64 or a string representing an f64",
        )),
    }
}

#[allow(non_camel_case_types)]
pub struct divide;

impl HelperDef for divide {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _handlebars: &'reg Handlebars<'reg>,
        _context: &'rc Context,
        _rc: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        // Get the first parameter (dividend)
        let dividend_value = helper
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("divide", 0))?
            .value();
        let dividend = parse_f64_value(dividend_value)?;

        // Get the second parameter (divisor)
        let divisor_value = helper
            .param(1)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("divide", 1))?
            .value();
        let divisor = parse_f64_value(divisor_value)?;

        if divisor == 0.0 {
            return Err(RenderError::new("Division by zero"));
        }

        let result = dividend / divisor;
        Ok(ScopedJson::Derived(JsonValue::from(result)))
    }
}

#[allow(non_camel_case_types)]
pub struct sum;

impl HelperDef for sum {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _handlebars: &'reg Handlebars<'reg>,
        _context: &'rc Context,
        _rc: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        // Iterates through all parameters of the helper.
        // Parses each parameter as a u64 value.
        // Accumulates the parsed values into a sum.
        let result: u64 = helper
            .params()
            .iter()
            .map(|p| {
                p.value()
                    .as_u64()
                    .ok_or(RenderErrorReason::InvalidParamType(
                        "couldn't parse as u64",
                    ))
            })
            .sum::<Result<u64, RenderErrorReason>>()?;

        // Returns the sum as a ScopedJson.
        Ok(ScopedJson::Derived(JsonValue::from(result)))
    }
}

#[allow(non_camel_case_types)]
pub struct multiply;

impl HelperDef for multiply {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _handlebars: &'reg Handlebars<'reg>,
        _context: &'rc Context,
        _rc: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        // Get the first parameter
        let first_value = helper
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("multiply", 0))?
            .value();
        let first_num = parse_f64_value(first_value)?;

        // Get the second parameter
        let second_value = helper
            .param(1)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("multiply", 1))?
            .value();
        let second_num = parse_f64_value(second_value)?;

        let result = first_num * second_num;
        Ok(ScopedJson::Derived(JsonValue::from(result)))
    }
}

#[allow(non_camel_case_types)]
pub struct modulo;

impl HelperDef for modulo {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _handlebars: &'reg Handlebars<'reg>,
        _context: &'rc Context,
        _rc: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        // Get the first parameter (dividend)
        let dividend_value = helper
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("modulo", 0))?
            .value();
        let dividend = parse_u64_value(dividend_value)?;

        // Get the second parameter (divisor)
        let divisor_value = helper
            .param(1)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("modulo", 1))?
            .value();
        let divisor = parse_u64_value(divisor_value)?;

        if divisor == 0 {
            return Err(RenderError::new("Modulo by zero"));
        }

        let result = dividend % divisor;
        Ok(ScopedJson::Derived(JsonValue::from(result)))
    }
}

#[allow(non_camel_case_types)]
pub struct next;

impl HelperDef for next {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _handlebars: &'reg Handlebars<'reg>,
        _context: &'rc Context,
        _rc: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        // Get the first parameter (array)
        let array_value = helper
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("next", 0))?
            .value();

        // Get the second parameter (index)
        let index_value = helper
            .param(1)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("next", 1))?
            .value();
        let index = parse_u64_value(index_value)?;

        // Check if the first parameter is an array
        let array = array_value.as_array().ok_or_else(|| {
            RenderError::new("First parameter must be an array")
        })?;

        // Calculate next index
        let next_index = (index + 1) as usize;

        // Return the next element or null if it doesn't exist
        let result = array.get(next_index).cloned().unwrap_or(JsonValue::Null);

        Ok(ScopedJson::Derived(result))
    }
}

#[allow(non_camel_case_types)]
pub struct parse_i64;

impl HelperDef for parse_i64 {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        helper: &Helper<'rc>,
        _r: &'reg Handlebars<'reg>,
        _: &'rc Context,
        _: &mut RenderContext<'reg, 'rc>,
    ) -> Result<ScopedJson<'rc>, RenderError> {
        let num_str: &str = helper
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("parse_i64", 0))?
            .value()
            .as_str()
            .ok_or(RenderErrorReason::InvalidParamType(
                "couldn't parse as str",
            ))?;
        let num_i64: i64 = num_str.parse::<i64>().map_err(|_| {
            RenderErrorReason::InvalidParamType("couldn't parse as i64")
        })?;

        Ok(ScopedJson::Derived(json!(num_i64)))
    }
}

pub fn format_dec_percentage(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let val_json = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex(
            "format_dec_percentage",
            0,
        ))?
        .value();

    let val = parse_f64_value(val_json)?;

    let val = (val * 100.0).clamp(0.00, 100.00);

    let formatted_number = format!("{:.2}", val);

    out.write(&formatted_number)?;

    Ok(())
}

pub fn format_percentage(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let val_json = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex(
            "format_percentage",
            0,
        ))?
        .value();

    let val = parse_f64_value(val_json)?;

    let formatted_number = format!("{:.2}", val);

    out.write(&formatted_number)?;

    Ok(())
}

pub fn format_percentage_one(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let val_json = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex(
            "format_percentage_one",
            0,
        ))?
        .value();

    let val = parse_f64_value(val_json)?;
    out.write(&format!("{val:.1}"))?;

    Ok(())
}

pub fn format_date(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    // Extract the date string from the first parameter
    let date_json: &Value = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("format_date", 0))?
        .value();

    let date_str: &str = date_json.as_str().ok_or_else(|| {
        warn!("couldn't parse as &str: date_json={date_json:?}");

        RenderErrorReason::InvalidParamType("couldn't parse as &str")
    })?;

    // Extract the dynamic format string from the second parameter
    let format_json: &Value = helper
        .param(1)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("format_date", 1))?
        .value();

    let format_str: &str = format_json.as_str().ok_or_else(|| {
        warn!("couldn't parse as &str: format_json={format_json:?}");

        RenderErrorReason::InvalidParamType("couldn't parse as &str")
    })?;

    // Detect the appropriate date parsing format dynamically
    let parsed_date = if date_str.contains(':') {
        // If the date string contains a time, assume "YYYY-MM-DD HH:MM:SS"
        DateTime::parse_from_str(date_str, "%Y-%m-%d %H:%M:%S")
            .map_err(|err| {
                RenderError::new(format!(
                    "Date parsing error: {err:?}, date_json={date_json:?}"
                ))
            })?
            .with_timezone(&Utc) // Never the server's clock zone
    } else {
        // Otherwise, assume it's just a date "YYYY-MM-DD" and add a time
        // placeholder
        DateTime::parse_from_str(
            &format!("{} 00:00:00", date_str),
            "%Y-%m-%d %H:%M:%S",
        )
        .map_err(|err| {
            RenderError::new(format!(
                "Date parsing error: {err:?}, date_json={date_json:?}"
            ))
        })?
        .with_timezone(&Utc) // Never the server's clock zone
    };

    // Format the date using the provided format string
    let formatted_date = parsed_date.format(format_str).to_string();

    // Write the formatted date to the output
    out.write(&formatted_date)?;

    Ok(())
}

/// Convert unix time to RFC2822 date and time format, like: Tue, 1 Jul 2003
/// 10:52:37 +0200.
pub fn timestamp_to_rfc2822(timestamp: i64) -> Result<String> {
    let dt = DateTime::<Utc>::from_timestamp(timestamp, 0)
        .with_context(|| "Error parsing timestamp")?;
    let statement_timestamp = std::panic::catch_unwind(|| dt.to_rfc2822())
        .map_err(|_| anyhow!("Error converting timestamp to RFC2822 format"))?;

    Ok(statement_timestamp)
}

/// Convert unix time to the given format
pub fn format_datetime(unix_time: i64, fmt: &str) -> Result<String> {
    let dt = DateTime::<Utc>::from_timestamp(unix_time, 0)
        .with_context(|| "Error parsing creation timestamp")?;
    let formatted_str = dt.format(fmt).to_string();
    Ok(formatted_str)
}

pub fn inc(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let index: u64 = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("inc", 0))?
        .value()
        .as_u64()
        .ok_or(RenderErrorReason::InvalidParamType("couldn't parse as u64"))?;

    let inc_index = index + 1;

    out.write(&inc_index.to_string())?;

    Ok(())
}

pub fn inc2(
    helper: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    let index: u64 = helper
        .param(0)
        .ok_or(RenderErrorReason::ParamNotFoundForIndex("inc2", 0))?
        .value()
        .as_u64()
        .ok_or(RenderErrorReason::InvalidParamType("couldn't parse as u64"))?;

    let inc_index = index + 2;

    out.write(&inc_index.to_string())?;

    Ok(())
}

pub fn to_json(
    h: &Helper,
    _: &Handlebars,
    _: &Context,
    _: &mut RenderContext,
    out: &mut dyn Output,
) -> HelperResult {
    // Get the first parameter (expected to be the data to serialize)
    if let Some(param) = h.param(0) {
        // Serialize the parameter to JSON
        let json =
            to_string(param.value()).unwrap_or_else(|_| "null".to_string());
        // Write the JSON to the template output
        out.write(&json)?;
    }
    Ok(())
}

#[allow(non_camel_case_types)]
pub struct eq;

impl HelperDef for eq {
    fn call<'reg: 'rc, 'rc>(
        &self,
        h: &Helper<'rc>,
        r: &'reg Handlebars<'reg>,
        ctx: &'rc Context,
        rc: &mut RenderContext<'reg, 'rc>,
        out: &mut dyn Output,
    ) -> HelperResult {
        let param0 = h
            .param(0)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("eq", 0))?
            .value();

        let param1 = h
            .param(1)
            .ok_or(RenderErrorReason::ParamNotFoundForIndex("eq", 1))?
            .value();

        let is_equal = match (param0, param1) {
            // Compare strings
            (Value::String(a), Value::String(b)) => a == b,
            // Compare numbers
            (Value::Number(a), Value::Number(b)) => a == b,
            // Compare booleans
            (Value::Bool(a), Value::Bool(b)) => a == b,
            // Compare null
            (Value::Null, Value::Null) => true,
            // For mixed types or other cases, compare as JSON values
            _ => param0 == param1,
        };

        if is_equal {
            // Render the block if the values are equal
            if let Some(template) = h.template() {
                template.render(r, ctx, rc, out)?;
            }
        } else {
            // Render the else block if the values are not equal
            if let Some(template) = h.inverse() {
                template.render(r, ctx, rc, out)?;
            }
        }

        Ok(())
    }
}

#[allow(non_camel_case_types)]
pub struct is_some;

impl HelperDef for is_some {
    fn call<'reg: 'rc, 'rc>(
        &self,
        h: &Helper<'rc>,
        r: &'reg Handlebars<'reg>,
        ctx: &'rc Context,
        rc: &mut RenderContext<'reg, 'rc>,
        out: &mut dyn Output,
    ) -> HelperResult {
        let has_value = h
            .param(0)
            .map(|param| !param.value().is_null())
            .unwrap_or(false);

        if has_value {
            if let Some(template) = h.template() {
                template.render(r, ctx, rc, out)?;
            }
        } else if let Some(template) = h.inverse() {
            template.render(r, ctx, rc, out)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{fill_pattern, render_template_text};
    use serde_json::{json, Map};

    #[test]
    fn compiled_templates_render_like_the_one_shot_functions() {
        use super::{
            render_template, CompiledTemplates, TemplateVariables,
            ELECTION_EVENT_TIMEZONE_VAR, ELECTION_TIMEZONE_VAR,
            TIMEZONE_TEXTS_VAR,
        };
        use std::collections::HashMap;

        let page = "<p>{{> body}}</p>{{#if missing}}x{{else}}-{{/if}}";
        let body = "{{sanitize_html title}} {{format_u64 votes}} \
            {{#each rows}}{{inc @index}}:{{format_percentage this}} {{/each}}\
            {{datetime_zone closes}} {{timezone_label closes}}";
        let mut closing_times = vec![];
        for zone in [None, Some("Europe/Madrid"), Some("Asia/Manila")] {
            let mut variables = Map::new();
            variables.insert("title".to_string(), json!("<b>A</b> & B"));
            variables.insert("votes".to_string(), json!(1_234_567));
            variables.insert("rows".to_string(), json!([12.5, 0.333]));
            variables
                .insert("closes".to_string(), json!("2026-07-01T10:00:00Z"));
            if let Some(zone) = zone {
                variables.insert(
                    ELECTION_EVENT_TIMEZONE_VAR.to_string(),
                    json!("UTC"),
                );
                variables
                    .insert(ELECTION_TIMEZONE_VAR.to_string(), json!(zone));
                variables.insert(
                    TIMEZONE_TEXTS_VAR.to_string(),
                    json!({
                        "defaults": {},
                        "overrides": {
                            format!("timezones.abbr.{zone}"): "Here"
                        }
                    }),
                );
            }
            let compiled = CompiledTemplates::new(
                [("page", page), ("body", body)],
                &variables,
            )
            .expect("templates compile");
            let templates = HashMap::from([
                ("page".to_string(), page.to_string()),
                ("body".to_string(), body.to_string()),
            ]);
            let expected_page =
                render_template("page", templates.clone(), variables.clone())
                    .unwrap();
            let expected_body =
                render_template_text(body, variables.clone()).unwrap();

            for _ in 0..2 {
                assert_eq!(
                    compiled.render("page", &variables).unwrap(),
                    expected_page
                );
                assert_eq!(
                    compiled.render("body", &variables).unwrap(),
                    expected_body
                );
            }
            assert_eq!(
                compiled
                    .render_variables(
                        "page",
                        &TemplateVariables::new(variables.clone())
                    )
                    .unwrap(),
                expected_page
            );
            closing_times.push(
                expected_body
                    .rsplit_once("% ")
                    .map(|(_, time)| time)
                    .unwrap_or(&expected_body)
                    .to_string(),
            );
        }
        assert!(closing_times[1].contains("12:00 Here"), "{closing_times:?}");
        assert!(closing_times[2].contains("18:00 Here"), "{closing_times:?}");
    }

    #[test]
    fn a_variable_set_between_renders_changes_only_that_variable() {
        use super::{CompiledTemplates, TemplateVariables};

        let templates = CompiledTemplates::new(
            [("copy", "{{title}} {{copy}}{{note}}")],
            &Map::new(),
        )
        .unwrap();
        let mut variables = Map::new();
        variables.insert("title".to_string(), json!("Results"));
        variables.insert("copy".to_string(), json!(1));
        let mut variables = TemplateVariables::new(variables);
        let render = |variables: &TemplateVariables| {
            templates.render_variables("copy", variables).unwrap()
        };

        assert_eq!(render(&variables), "Results 1");
        variables.insert("copy", json!(2));
        variables.insert("note", json!("!"));
        assert_eq!(render(&variables), "Results 2!");
        assert_eq!(variables.get("copy"), Some(&json!(2)));
        assert_eq!(variables.get("title"), Some(&json!("Results")));
        assert_eq!(variables.get("other"), None);
    }

    #[test]
    fn a_template_that_cannot_be_compiled_or_found_is_an_error() {
        use super::CompiledTemplates;

        assert!(CompiledTemplates::new([("broken", "{{#if}}")], &Map::new())
            .is_err());
        let templates =
            CompiledTemplates::new([("page", "text")], &Map::new()).unwrap();
        assert_eq!(templates.render("page", &Map::new()).unwrap(), "text");
        assert!(templates.render("another", &Map::new()).is_err());
    }

    #[test]
    fn url_encode_keeps_dynamic_data_in_one_query_value() {
        let mut variables = Map::new();
        variables
            .insert("value".to_string(), json!("a&admin=true 50% \"Málaga\""));

        let rendered = render_template_text(
            "https://vote.example/login?login_hint__reference={{url_encode value}}",
            variables,
        )
        .expect("template should render");

        assert_eq!(
            rendered,
            "https://vote.example/login?login_hint__reference=a%26admin%3Dtrue%2050%25%20%22M%C3%A1laga%22"
        );
    }

    #[test]
    fn url_encode_rejects_non_string_values() {
        let mut variables = Map::new();
        variables.insert("value".to_string(), json!(["private", "values"]));

        assert!(
            render_template_text("{{url_encode value}}", variables).is_err()
        );
    }

    fn render(template: &str, variables: serde_json::Value) -> String {
        let serde_json::Value::Object(variables) = variables else {
            panic!("variables must be a JSON object");
        };
        render_template_text(template, variables)
            .expect("template should render")
    }

    #[test]
    fn concat_joins_present_values_with_a_space() {
        assert_eq!(
            render(
                "{{concat first middle last}}",
                json!({"first": "Jane", "middle": "Q", "last": "Doe"}),
            ),
            "Jane Q Doe"
        );
    }

    #[test]
    fn concat_skips_missing_null_empty_and_blank_values() {
        assert_eq!(
            render(
                "[{{concat first missing nothing empty blank last}}]",
                json!({
                    "first": "Jane",
                    "nothing": null,
                    "empty": "",
                    "blank": "   ",
                    "last": "Doe",
                }),
            ),
            "[Jane Doe]"
        );
    }

    #[test]
    fn concat_trims_each_value() {
        assert_eq!(
            render(
                "[{{concat first last sep=\",\"}}]",
                json!({"first": "  Jane ", "last": "\tDoe\n"}),
            ),
            "[Jane,Doe]"
        );
    }

    #[test]
    fn concat_uses_a_custom_separator_only_between_present_values() {
        assert_eq!(
            render(
                "[{{concat unit missing city province sep=\", \"}}]",
                json!({"unit": "", "city": "Denbigh", "province": "ON"}),
            ),
            "[Denbigh, ON]"
        );
    }

    #[test]
    fn concat_flattens_arrays_and_skips_their_empty_items() {
        assert_eq!(
            render(
                "{{concat user.attributes.names last}}",
                json!({
                    "user": {"attributes": {"names": ["Jane", "", null, " Q "]}},
                    "last": "Doe",
                }),
            ),
            "Jane Q Doe"
        );
    }

    #[test]
    fn concat_renders_numbers_and_literals() {
        assert_eq!(
            render("{{concat number \"Main St\" 7}}", json!({"number": 1234}),),
            "1234 Main St 7"
        );
    }

    #[test]
    fn concat_renders_nothing_when_every_value_is_missing() {
        assert_eq!(
            render(
                "[{{concat missing nothing blank sep=\", \"}}]",
                json!({"nothing": null, "blank": " "}),
            ),
            "[]"
        );
        assert_eq!(render("[{{concat}}]", json!({})), "[]");
    }

    #[test]
    fn format_pattern_fills_each_placeholder_with_the_next_character() {
        assert_eq!(
            render(
                "{{format_pattern code \"### ###\"}}",
                json!({"code": "K0H1L0"}),
            ),
            "K0H 1L0"
        );
    }

    #[test]
    fn format_pattern_ignores_spaces_in_the_value() {
        assert_eq!(
            render(
                "{{format_pattern code \"### ###\"}}",
                json!({"code": " K0H 1L0 "}),
            ),
            "K0H 1L0"
        );
    }

    #[test]
    fn format_pattern_returns_the_trimmed_value_when_counts_differ() {
        assert_eq!(
            render(
                "[{{format_pattern code \"### ###\"}}]",
                json!({"code": " 90210 "}),
            ),
            "[90210]"
        );
        assert_eq!(
            render(
                "[{{format_pattern code \"### ###\"}}]",
                json!({"code": "K0H1L0X"}),
            ),
            "[K0H1L0X]"
        );
    }

    #[test]
    fn format_pattern_renders_nothing_for_missing_values() {
        assert_eq!(
            render(
                "[{{format_pattern missing \"### ###\"}}{{format_pattern nothing \"### ###\"}}]",
                json!({"nothing": null}),
            ),
            "[]"
        );
    }

    #[test]
    fn upper_uppercases_values_and_renders_nothing_for_missing_ones() {
        assert_eq!(
            render(
                "[{{upper country}}][{{upper missing}}]",
                json!({"country": "Ca"}),
            ),
            "[CA][]"
        );
    }

    #[test]
    fn helpers_compose_as_subexpressions() {
        let template = "{{concat user.corr_city user.corr_province (format_pattern user.corr_postal_code \"### ###\") (upper user.corr_country_name)}}";

        assert_eq!(
            render(
                template,
                json!({"user": {
                    "corr_city": "Denbigh",
                    "corr_province": "ON",
                    "corr_postal_code": "K0H1L0",
                    "corr_country_name": "Ca",
                }}),
            ),
            "Denbigh ON K0H 1L0 CA"
        );
        assert_eq!(
            render(template, json!({"user": {"corr_city": "Denbigh"}})),
            "Denbigh"
        );
    }

    #[test]
    fn fill_pattern_treats_other_pattern_characters_as_literals() {
        assert_eq!(
            fill_pattern("12345678".chars(), "dddd-dddd", 'd'),
            Some("1234-5678".to_string())
        );
        assert_eq!(fill_pattern("123".chars(), "dddd", 'd'), None);
        assert_eq!(fill_pattern("12345".chars(), "dddd", 'd'), None);
    }
}
