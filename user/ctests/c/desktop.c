/* The libraries that labwc and Pango need: GLib, libffi's interface, libxml2, FriBidi. */

#include "tests.h"

#include <errno.h>
#include <fcntl.h>
#include <ffi.h>
#include <fribidi.h>
#include <glib-object.h>
#include <libxml/parser.h>
#include <libxml/tree.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

static double add_up(int a, double b, signed char c, float d, long e, double f, int g, int h, int i,
                     int j, short k) {
    return a + b + c + d + e + f + g + h + i + j + k;
}

static float half(float x) { return x / 2; }

static signed char negate(signed char x) { return -x; }

/* More floats than there are registers for them. */
static double many(double a, double b, double c, double d, double e, double f, double g, double h,
                   double i, double j) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h + 9 * i + 10 * j;
}

static void test_ffi(void) {
    ffi_cif cif;
    ffi_type *types[] = {&ffi_type_sint32, &ffi_type_double, &ffi_type_sint8,  &ffi_type_float,
                         &ffi_type_sint64, &ffi_type_double, &ffi_type_sint32, &ffi_type_sint32,
                         &ffi_type_sint32, &ffi_type_sint32, &ffi_type_sint16};
    int a = 1, g = 7, h = 8, i = 9, j = -10;
    double b = 2.5, f = 0.25, sum = 0;
    signed char c = -3;
    float d = 4.5f;
    long e = 1l << 40;
    short k = -11;
    void *values[] = {&a, &b, &c, &d, &e, &f, &g, &h, &i, &j, &k};
    CHECK(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 11, &ffi_type_double, types) == FFI_OK);
    ffi_call(&cif, FFI_FN(add_up), &sum, values);
    CHECK(sum == add_up(a, b, c, d, e, f, g, h, i, j, k));

    ffi_type *one[] = {&ffi_type_float};
    void *value[] = {&d};
    float smaller = 0;
    CHECK(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 1, &ffi_type_float, one) == FFI_OK);
    ffi_call(&cif, FFI_FN(half), &smaller, value);
    CHECK(smaller == 2.25f);

    /* Small results fill a whole register. */
    ffi_arg wide = 0;
    one[0] = &ffi_type_sint8;
    value[0] = &c;
    CHECK(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 1, &ffi_type_sint8, one) == FFI_OK);
    ffi_call(&cif, FFI_FN(negate), &wide, value);
    CHECK((signed char)wide == 3);

    ffi_type *doubles[10];
    double numbers[10];
    void *places[10];
    for (int n = 0; n < 10; n++) {
        doubles[n] = &ffi_type_double;
        numbers[n] = n + 1;
        places[n] = &numbers[n];
    }
    CHECK(ffi_prep_cif(&cif, FFI_DEFAULT_ABI, 10, &ffi_type_double, doubles) == FFI_OK);
    ffi_call(&cif, FFI_FN(many), &sum, places);
    CHECK(sum == 385);
}

/* A small class with a signal and a property. */
typedef struct {
    GObject parent;
    int size;
} Box;
typedef struct {
    GObjectClass parent;
} BoxClass;
G_DEFINE_TYPE(Box, box, G_TYPE_OBJECT)

static int boxes_gone;

static void box_finalize(GObject *object) {
    boxes_gone++;
    G_OBJECT_CLASS(box_parent_class)->finalize(object);
}

static void box_set(GObject *object, guint id, const GValue *value, GParamSpec *spec) {
    ((Box *)object)->size = g_value_get_int(value);
}

static void box_get(GObject *object, guint id, GValue *value, GParamSpec *spec) {
    g_value_set_int(value, ((Box *)object)->size);
}

static void box_class_init(BoxClass *class) {
    GObjectClass *object = G_OBJECT_CLASS(class);
    object->finalize = box_finalize;
    object->set_property = box_set;
    object->get_property = box_get;
    g_object_class_install_property(
        object, 1, g_param_spec_int("size", NULL, NULL, 0, 100, 5, G_PARAM_READWRITE | G_PARAM_CONSTRUCT));
    g_signal_new("scaled", box_get_type(), G_SIGNAL_RUN_LAST, 0, NULL, NULL, NULL, G_TYPE_DOUBLE, 2,
                 G_TYPE_DOUBLE, G_TYPE_STRING);
}

static void box_init(Box *box) {}

static double on_scaled(Box *box, double by, const char *why, gpointer data) {
    CHECK(strcmp(why, "test") == 0);
    CHECK(data == &boxes_gone);
    return box->size * by;
}

static void on_notify(Box *box, GParamSpec *spec, gpointer data) {
    CHECK(strcmp(spec->name, "size") == 0);
    ++*(int *)data;
}

static void test_objects(void) {
    Box *box = g_object_new(box_get_type(), NULL);
    CHECK(box->size == 5);
    int changes = 0, size = 0;
    g_signal_connect(box, "notify::size", G_CALLBACK(on_notify), &changes);
    g_signal_connect(box, "scaled", G_CALLBACK(on_scaled), &boxes_gone);
    g_object_set(box, "size", 12, NULL);
    g_object_get(box, "size", &size, NULL);
    CHECK(size == 12);
    CHECK(changes == 1);
    double result = 0;
    g_signal_emit_by_name(box, "scaled", 1.5, "test", &result);
    CHECK(result == 18);
    g_object_unref(box);
    CHECK(boxes_gone == 1);
}

static gboolean tick(gpointer data) { return ++*(int *)data < 3; }

static gboolean stop(gpointer loop) {
    g_main_loop_quit(loop);
    return G_SOURCE_REMOVE;
}

static void test_glib(void) {
    GString *text = g_string_new(NULL);
    g_string_append_printf(text, "%s %d %.2f", "glib", 7, 0.5);
    CHECK(strcmp(text->str, "glib 7 0.50") == 0);
    g_string_free(text, TRUE);

    GHashTable *table = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    for (int i = 0; i < 500; i++)
        g_hash_table_insert(table, g_strdup_printf("key %d", i), GINT_TO_POINTER(i));
    CHECK(g_hash_table_size(table) == 500);
    CHECK(GPOINTER_TO_INT(g_hash_table_lookup(table, "key 321")) == 321);
    g_hash_table_unref(table);

    char **parts = g_strsplit("a,b,,c", ",", -1);
    CHECK(g_strv_length(parts) == 4);
    g_strfreev(parts);
    char *upper = g_utf8_strup("stra\u00dfe \u00e9", -1);
    CHECK(strcmp(upper, "STRASSE \u00c9") == 0);
    g_free(upper);

    int argc = 0;
    char **argv = NULL;
    CHECK(g_shell_parse_argv("run 'two words' \"x y\" z", &argc, &argv, NULL));
    CHECK(argc == 4 && strcmp(argv[1], "two words") == 0);
    g_strfreev(argv);

    GKeyFile *keys = g_key_file_new();
    CHECK(g_key_file_load_from_data(keys, "[Panel]\nsize=32\nname=Minux\n", -1, 0, NULL));
    CHECK(g_key_file_get_integer(keys, "Panel", "size", NULL) == 32);
    GError *error = NULL;
    CHECK(g_key_file_get_string(keys, "Panel", "missing", &error) == NULL);
    CHECK(g_error_matches(error, G_KEY_FILE_ERROR, G_KEY_FILE_ERROR_KEY_NOT_FOUND));
    g_clear_error(&error);
    g_key_file_unref(keys);

    int ticks = 0;
    GMainLoop *loop = g_main_loop_new(NULL, FALSE);
    g_timeout_add(5, tick, &ticks);
    g_timeout_add(100, stop, loop);
    g_main_loop_run(loop);
    CHECK(ticks == 3);
    g_main_loop_unref(loop);
}

static void test_xml(void) {
    static const char text[] = "<?xml version=\"1.0\"?>\n<labwc_config><!-- hm -->"
                               "<theme name='Easton &amp; co'><cornerRadius>8</cornerRadius></theme>"
                               "</labwc_config>";
    xmlDoc *document = xmlReadMemory(text, sizeof text - 1, NULL, NULL, 0);
    CHECK(document != NULL);
    if (!document)
        return;
    xmlNode *root = xmlDocGetRootElement(document);
    CHECK(xmlStrcmp(root->name, BAD_CAST "labwc_config") == 0);
    xmlNode *theme = xmlFirstElementChild(root);
    xmlChar *name = xmlGetProp(theme, BAD_CAST "name");
    CHECK(xmlStrcmp(name, BAD_CAST "Easton & co") == 0);
    xmlFree(name);
    xmlChar *radius = xmlNodeGetContent(xmlFirstElementChild(theme));
    CHECK(xmlStrcmp(radius, BAD_CAST "8") == 0);
    xmlFree(radius);
    xmlFreeDoc(document);
    CHECK(xmlReadMemory("<a><b></a>", 10, NULL, NULL, XML_PARSE_NOERROR | XML_PARSE_NOWARNING) == NULL);
}

static void test_direction(void) {
    /* Latin letters, then three Hebrew ones. */
    const FriBidiChar in[] = {'a', 'b', ' ', 0x5d0, 0x5d1, 0x5d2};
    FriBidiChar out[7];
    FriBidiParType base = FRIBIDI_PAR_ON;
    CHECK(fribidi_log2vis(in, 6, &base, out, NULL, NULL, NULL) != 0);
    CHECK(base == FRIBIDI_PAR_LTR);
    const FriBidiChar expected[] = {'a', 'b', ' ', 0x5d2, 0x5d1, 0x5d0};
    CHECK(memcmp(out, expected, sizeof expected) == 0);
}

/* wlroots hands out the keyboard's layout in one of these. */
static void test_named_memory(void) {
    int writer = shm_open("/ctests", O_RDWR | O_CREAT | O_EXCL, 0600);
    CHECK(writer >= 0);
    CHECK(shm_open("/ctests", O_RDWR | O_CREAT | O_EXCL, 0600) == -1 && errno == EEXIST);
    int reader = shm_open("/ctests", O_RDONLY, 0);
    CHECK(reader >= 0);
    CHECK(shm_unlink("/ctests") == 0);
    CHECK(shm_open("/ctests", O_RDONLY, 0) == -1 && errno == ENOENT);
    CHECK(ftruncate(writer, 8192) == 0);
    char *to = mmap(NULL, 8192, PROT_READ | PROT_WRITE, MAP_SHARED, writer, 0);
    char *from = mmap(NULL, 8192, PROT_READ, MAP_SHARED, reader, 0);
    CHECK(to != MAP_FAILED && from != MAP_FAILED);
    if (to != MAP_FAILED && from != MAP_FAILED) {
        strcpy(to + 5000, "shared");
        CHECK(strcmp(from + 5000, "shared") == 0);
    }
    close(writer);
    close(reader);
}

int test_desktop(void) {
    test_ffi();
    test_named_memory();
    test_glib();
    test_objects();
    test_xml();
    test_direction();
    return failures;
}
