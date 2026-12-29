#pragma once
/* TEMPORARY, until Pango is here */
#include <cairo.h>
#include <pango/pango-font.h>
typedef struct {int x,y,width,height;} PangoRectangle;
typedef struct _GObject PangoLayout, PangoContext; typedef void PangoFontMap;
#define PANGO_SCALE 1024
#define PANGO_ELLIPSIZE_END 3
#define PANGO_ELLIPSIZE_MIDDLE 2
extern int stub_text_w; 
static inline PangoFontDescription *pango_font_description_new(void){return (void*)1;}
#define pango_font_description_set_family(a,b)
#define pango_font_description_set_size(a,b)
#define pango_font_description_set_style(a,b)
#define pango_font_description_set_weight(a,b)
#define pango_font_description_free(a) (void)(a)
#define pango_cairo_create_layout(c) ((PangoLayout*)g_object_new(G_TYPE_OBJECT,NULL))
#define pango_context_set_round_glyph_positions(a,b)
#define pango_layout_set_font_description(a,b)
#define pango_layout_set_text(a,s,n) stub_text_w = 8*(int)strlen(s)
#define pango_layout_set_markup(a,s,n)
#define pango_layout_set_single_paragraph_mode(a,b)
#define pango_layout_set_width(a,b)
#define pango_layout_set_ellipsize(a,b)
#define pango_layout_get_extents(a,b,r) (*(r)=(PangoRectangle){0,0,stub_text_w,16})
#define pango_extents_to_pixels(a,b)
#define pango_cairo_context_set_font_options(a,b) (void)ctx
#define pango_layout_get_context(a) NULL
#define pango_cairo_update_layout(a,b)
#define pango_cairo_show_layout(c,b) do{cairo_rectangle(c,0,4,width,8);cairo_fill(c);}while(0)
#define pango_cairo_font_map_get_default() NULL
#define pango_cairo_font_map_set_default(a)
#define pango_font_map_create_context(a) ((PangoContext*)g_object_new(G_TYPE_OBJECT,NULL))
#define pango_layout_new(a) ((PangoLayout*)g_object_new(G_TYPE_OBJECT,NULL))
#define pango_layout_get_unknown_glyphs_count(a) 0
