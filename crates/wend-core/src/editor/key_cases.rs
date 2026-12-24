//! What the default keys do to a text and its selection, a case a line. The view of a case has
//! 6 rows, so half a screen is 3.

use wend_text::Mode;

use super::testing::{check, check_modes};

#[test]
fn e_selects_to_the_end_of_the_word() {
    check("#[h|]#ello world", "e", "#[hello|]# world");
    check("#[h|]#ello world", "ee", "hello#[ world|]#");
    check("#[l|]#ong_name", "ee", "long#[_name|]#");
    check("a#[b|]#  \ncd", "e", "ab#[  |]#\ncd");
    check("ab#[ |]# \ncd", "ee", "ab  \n#[cd|]#");
}

#[test]
fn gh_and_gl_go_to_the_ends_of_the_line() {
    check("one\n  t#[w|]#o\n", "gh", "one\n#[ |]# two\n");
    check("#[o|]#ne two\nthree", "gl", "one tw#[o|]#\nthree");
    check_modes(
        (Mode::Select, "one t#[w|]#o"),
        "gh",
        (Mode::Select, "#[|one tw]#o"),
    );
}

#[test]
fn braces_select_a_paragraph_at_a_time() {
    check("#[a|]#\nb\n\nc\nd\n\ne", "}", "#[a\nb\n\n|]#c\nd\n\ne");
    check("#[a|]#\nb\n\nc\nd\n\ne", "}}", "a\nb\n\n#[c\nd\n\n|]#e");
    check("a\n\nc\nd#[e|]#", "{", "a\n\n#[|c\nde]#");
    check("a\nb\n\n#[c|]#\nd", "{", "#[|a\nb\n\n]#c\nd");
    // The cursor is on the end of the blank lines, which are left behind
    check("#[\n|]#a\nb", "}", "\n#[a\nb|]#");
}

#[test]
fn percent_selects_all_and_semicolon_drops_down_to_the_cursor() {
    check("on#[e|]#\ntwo", "%", "#[one\ntwo|]#");
    check("a #[|two]# b", ";", "a #[t|]#wo b");
    check_modes(
        (Mode::Select, "#[one|]# two"),
        ";",
        (Mode::Select, "on#[e|]# two"),
    );
}

#[test]
fn m_goes_to_the_matching_bracket() {
    check("f#[(|]#a(b)c)d", "m", "f(a(b)c#[)|]#d");
    check("f(a(b)c#[)|]#d", "m", "f#[(|]#a(b)c)d");
    check("#[{|]#\n  [x]\n}", "m", "{\n  [x]\n#[}|]#");
    check_modes(
        (Mode::Select, "#[(|]#ab)c"),
        "m",
        (Mode::Select, "#[(ab)|]#c"),
    );
}

#[test]
fn f_selects_to_a_character_and_t_up_to_it() {
    check("#[o|]#ne two", "ft", "#[one t|]#wo");
    check("#[o|]#ne two", "to", "#[one tw|]#o");
    check("#[o|]#ne\ntwo", "fw", "#[one\ntw|]#o");
    check("#[o|]#ne two", "f<space>", "#[one |]#two");
    check("#[a|]#<b", "f<lt>", "#[a<|]#b");
    check("#[a|]#bxxb", "tb", "#[abxx|]#b");
    check_modes(
        (Mode::Select, "#[one|]# two"),
        "fw",
        (Mode::Select, "#[one tw|]#o"),
    );
    // Escape gives the `f` up and nothing else: by itself it drops the selection
    check("#[one|]# two", "f<esc>", "#[one|]# two");
}

#[test]
fn control_d_and_u_move_half_a_screen() {
    let down = "a\nb\nc\n#[d|]#\ne\nf\ng\nh\ni\nj";
    check("#[a|]#\nb\nc\nd\ne\nf\ng\nh\ni\nj", "<C-d>", down);
    check(down, "<C-u>", "#[a|]#\nb\nc\nd\ne\nf\ng\nh\ni\nj");
    check(
        "a\nb\nc\nd\ne\nf\ng\nh\ni\n#[j|]#",
        "<C-u>",
        "a\nb\nc\nd\ne\nf\n#[g|]#\nh\ni\nj",
    );
    check("a\n#[b|]#\nc", "<C-d>", "a\nb\n#[c|]#");
    check("ab#[c|]#\nx\nx\ndef", "<C-d>", "abc\nx\nx\nde#[f|]#");
    check_modes(
        (Mode::Select, "#[a|]#\nb\nc\nd\ne"),
        "<C-d>",
        (Mode::Select, "#[a\nb\nc\nd|]#\ne"),
    );
}
