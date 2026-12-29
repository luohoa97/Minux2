/* Finds out which characters are meant as colorful emoji. pango-emoji.c includes this.
 *
 * Pango comes with one from Google, which is only under the Apache License 2.0. Programs under
 * the GPL 2 can't have that built in, so this is another, written from the description of emoji
 * in https://www.unicode.org/reports/tr51/. It's under the MIT license. */

/* Whether this is an emoji by itself, or can become one with what comes after it. */
static bool is_emoji_base(unsigned char type) {
    switch (type) {
    case EMOJI:
    case EMOJI_TEXT_PRESENTATION:
    case EMOJI_EMOJI_PRESENTATION:
    case EMOJI_MODIFIER_BASE:
    case EMOJI_MODIFIER:
    case EMOJI_VS_BASE:
    case TAG_BASE:
        return true;
    default:
        return false;
    }
}

/* Goes past `type` if it's next. */
static bool skip(emoji_text_iter_t *at, emoji_text_iter_t end, unsigned char type) {
    if (*at == end || **at != type)
        return false;
    ++*at;
    return true;
}

/* Goes past one emoji with everything that changes how it looks, but not what is joined to
 * it. Says whether all of that is an emoji, and not text. */
static bool skip_element(emoji_text_iter_t *at, emoji_text_iter_t end, bool *has_vs) {
    unsigned char base = *(*at)++;
    bool shown = base != EMOJI_TEXT_PRESENTATION && base != EMOJI_VS_BASE && base != EMOJI;
    if (skip(at, end, VS16))
        shown = *has_vs = true;
    else if (skip(at, end, EMOJI_MODIFIER))
        shown = true;
    if (skip(at, end, COMBINING_ENCLOSING_CIRCLE_BACKSLASH))
        shown = true;
    if (base == TAG_BASE) {
        /* The flag of a region. Without its end, the tags mean nothing. */
        emoji_text_iter_t tags = *at;
        while (skip(&tags, end, TAG_SEQUENCE))
            continue;
        if (tags != *at && skip(&tags, end, TAG_TERM))
            *at = tags;
    }
    return shown;
}

/* Returns where the first emoji or the first other character ends. `has_vs` says whether the
 * text asks for color, or for none, instead of leaving that to the font. */
static emoji_text_iter_t scan_emoji_presentation(emoji_text_iter_t at, emoji_text_iter_t end,
                                                 bool *is_emoji, bool *has_vs) {
    *is_emoji = *has_vs = false;
    if (at == end)
        return at;
    if ((is_emoji_base(*at) || *at == KEYCAP_BASE) && at + 1 < end && at[1] == VS15) {
        *has_vs = true;
        return at + 2;
    }
    if (*at == KEYCAP_BASE) {
        at++;
        if (skip(&at, end, VS16)) {
            *is_emoji = *has_vs = true;
            skip(&at, end, COMBINING_ENCLOSING_KEYCAP);
        }
        return at;
    }
    if (*at == REGIONAL_INDICATOR) {
        /* Two of them are a flag. */
        *is_emoji = true;
        at++;
        skip(&at, end, REGIONAL_INDICATOR);
        return at;
    }
    if (!is_emoji_base(*at))
        return at + 1;
    *is_emoji = skip_element(&at, end, has_vs);
    /* Several that are joined, such as a family. */
    while (at + 1 < end && *at == ZWJ && is_emoji_base(at[1])) {
        at++;
        skip_element(&at, end, has_vs);
        *is_emoji = true;
    }
    return at;
}
