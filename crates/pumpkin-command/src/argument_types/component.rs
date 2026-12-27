use pumpkin_data::translation;
use pumpkin_util::text::TextComponent;

use crate::argument_types::argument_type::{ArgumentType, JavaClientArgumentType};
use crate::context::command_context::CommandContext;
use crate::errors::command_syntax_error::CommandSyntaxError;
use crate::errors::error_types::CommandErrorType;
use crate::snbt::SnbtParser;
use crate::string_reader::StringReader;
use crate::suggestion::suggestions::{Suggestions, SuggestionsBuilder};

pub const ERROR_INVALID_JSON: CommandErrorType<1> = CommandErrorType::new(
    translation::java::ARGUMENT_COMPONENT_INVALID,
    translation::java::ARGUMENT_COMPONENT_INVALID,
);

#[derive(Clone, Copy)]
pub struct ComponentArgumentType;

impl<S: crate::source::CommandSource> ArgumentType<S> for ComponentArgumentType {
    type Item = TextComponent;

    fn parse(&self, reader: &mut StringReader) -> Result<Self::Item, CommandSyntaxError> {
        let start = reader.cursor();
        let error = match SnbtParser::parse_for_commands(reader) {
            Ok(tag) => match TextComponent::try_from_nbt(&tag) {
                Some(component) => return Ok(component),
                None => {
                    ERROR_INVALID_JSON.create(reader, TextComponent::text("not a text component"))
                }
            },
            Err(error) => error,
        };
        // JSON escapes that SNBT does not know.
        reader.set_cursor(start);
        if let Ok(component) = serde_json::from_str(reader.remaining_part()) {
            reader.set_cursor(reader.string().len());
            return Ok(component);
        }
        Err(error)
    }

    fn client_side_parser(&'_ self) -> JavaClientArgumentType {
        JavaClientArgumentType::Component
    }

    fn list_suggestions(
        &self,
        _context: &CommandContext<S>,
        builder: SuggestionsBuilder,
    ) -> Suggestions {
        builder.build()
    }
}

impl ComponentArgumentType {
    pub fn get<S: crate::source::CommandSource>(
        context: &CommandContext<S>,
        name: &str,
    ) -> Result<TextComponent, CommandSyntaxError> {
        context.get_argument::<TextComponent>(name).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::DummySource;

    fn parse(input: &str) -> Result<(String, String), CommandSyntaxError> {
        let mut reader = StringReader::new(input);
        let component = ArgumentType::<DummySource>::parse(&ComponentArgumentType, &mut reader)?;
        Ok((component.get_text(), reader.remaining_part().to_owned()))
    }

    #[test]
    fn text_is_read_as_snbt_and_leaves_following_input() {
        for (input, text, rest) in [
            (r#"{text:"Bar",color:"red"}"#, "Bar", ""),
            (r#"{"text":"Bar","bold":true} next"#, "Bar", " next"),
            (r#"["a",{text:"b"}]"#, "ab", ""),
            (r#""two words""#, "two words", ""),
            ("'x' next", "x", " next"),
            ("word", "word", ""),
        ] {
            let parsed = parse(input).unwrap();
            assert_eq!(parsed, (text.to_owned(), rest.to_owned()), "{input}");
        }
    }

    #[test]
    fn broken_text_is_refused() {
        for input in [r#"{text:"Bar""#, "{}", ""] {
            assert!(parse(input).is_err(), "{input}");
        }
    }
}
