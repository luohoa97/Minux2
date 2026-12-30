/* The part of PulseAudio's client library that KDE's volume control calls. What happens there is
 * in `without/pulse.cpp`, which asks Minux's own sound service. The names, numbers and types are
 * PulseAudio's. */
#pragma once

#include <math.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PA_CHECK_VERSION(major, minor, micro) ((major) <= 17)

#define PA_INVALID_INDEX ((uint32_t)-1)
#define PA_CHANNELS_MAX 32U

typedef struct pa_context pa_context;
typedef struct pa_operation pa_operation;
typedef struct pa_proplist pa_proplist;
typedef struct pa_stream pa_stream;
typedef struct pa_mainloop_api pa_mainloop_api;
typedef struct pa_glib_mainloop pa_glib_mainloop;
typedef struct pa_spawn_api pa_spawn_api;
typedef int64_t pa_usec_t;

/* Volumes. */

typedef uint32_t pa_volume_t;

#define PA_VOLUME_NORM ((pa_volume_t)0x10000U)
#define PA_VOLUME_MUTED ((pa_volume_t)0U)
#define PA_VOLUME_MAX ((pa_volume_t)UINT32_MAX / 2)
/* 11 decibels more than normal. */
#define PA_VOLUME_UI_MAX ((pa_volume_t)99957)

typedef struct pa_cvolume {
	uint8_t channels;
	pa_volume_t values[PA_CHANNELS_MAX];
} pa_cvolume;

typedef enum pa_channel_position {
	PA_CHANNEL_POSITION_INVALID = -1,
	PA_CHANNEL_POSITION_MONO = 0,
} pa_channel_position_t;

typedef struct pa_channel_map {
	uint8_t channels;
	pa_channel_position_t map[PA_CHANNELS_MAX];
} pa_channel_map;

pa_cvolume *pa_cvolume_init(pa_cvolume *volume);
pa_volume_t pa_cvolume_max(const pa_cvolume *volume);
int pa_cvolume_equal(const pa_cvolume *a, const pa_cvolume *b);
int pa_channel_map_equal(const pa_channel_map *a, const pa_channel_map *b);
const char *pa_channel_position_to_string(pa_channel_position_t position);
const char *pa_channel_position_to_pretty_string(pa_channel_position_t position);
pa_volume_t pa_sw_volume_from_linear(double factor);

/* Properties. */

#define PA_PROP_APPLICATION_ID "application.id"
#define PA_PROP_APPLICATION_NAME "application.name"
#define PA_PROP_APPLICATION_ICON_NAME "application.icon_name"
#define PA_PROP_DEVICE_FORM_FACTOR "device.form_factor"

pa_proplist *pa_proplist_new(void);
void pa_proplist_free(pa_proplist *list);
int pa_proplist_sets(pa_proplist *list, const char *key, const char *value);
const char *pa_proplist_gets(const pa_proplist *list, const char *key);
const char *pa_proplist_iterate(const pa_proplist *list, void **state);

/* What there is. */

typedef enum pa_port_available {
	PA_PORT_AVAILABLE_UNKNOWN = 0,
	PA_PORT_AVAILABLE_NO = 1,
	PA_PORT_AVAILABLE_YES = 2,
} pa_port_available_t;

typedef struct pa_sink_port_info {
	const char *name;
	const char *description;
	uint32_t priority;
	int available;
	const char *availability_group;
	uint32_t type;
} pa_sink_port_info;
typedef pa_sink_port_info pa_source_port_info;

typedef struct pa_sink_info {
	const char *name;
	uint32_t index;
	const char *description;
	pa_channel_map channel_map;
	pa_cvolume volume;
	int mute;
	uint32_t monitor_source;
	uint32_t flags;
	pa_proplist *proplist;
	pa_volume_t base_volume;
	int state;
	uint32_t card;
	pa_sink_port_info **ports;
	pa_sink_port_info *active_port;
} pa_sink_info;

/* There is no microphone, so nothing ever fills in one of these. */
typedef struct pa_source_info {
	const char *name;
	uint32_t index;
	const char *description;
	pa_channel_map channel_map;
	pa_cvolume volume;
	int mute;
	uint32_t monitor_of_sink;
	uint32_t flags;
	pa_proplist *proplist;
	pa_volume_t base_volume;
	int state;
	uint32_t card;
	pa_source_port_info **ports;
	pa_source_port_info *active_port;
} pa_source_info;

typedef struct pa_sink_input_info {
	uint32_t index;
	const char *name;
	uint32_t client;
	uint32_t sink;
	pa_channel_map channel_map;
	pa_cvolume volume;
	int mute;
	pa_proplist *proplist;
	int corked;
	int has_volume;
	int volume_writable;
} pa_sink_input_info;

typedef struct pa_source_output_info {
	uint32_t index;
	const char *name;
	uint32_t client;
	uint32_t source;
	pa_proplist *proplist;
	int corked;
	pa_channel_map channel_map;
	pa_cvolume volume;
	int mute;
	int has_volume;
	int volume_writable;
} pa_source_output_info;

typedef struct pa_client_info {
	uint32_t index;
	const char *name;
	pa_proplist *proplist;
} pa_client_info;

typedef struct pa_card_profile_info2 {
	const char *name;
	const char *description;
	uint32_t n_sinks;
	uint32_t n_sources;
	uint32_t priority;
	int available;
} pa_card_profile_info2;

typedef struct pa_card_port_info {
	const char *name;
	const char *description;
	uint32_t priority;
	int available;
	int direction;
	pa_proplist *proplist;
	int64_t latency_offset;
	const char *availability_group;
	uint32_t type;
} pa_card_port_info;

typedef struct pa_card_info {
	uint32_t index;
	const char *name;
	pa_proplist *proplist;
	pa_card_port_info **ports;
	pa_card_profile_info2 **profiles2;
	pa_card_profile_info2 *active_profile2;
} pa_card_info;

typedef struct pa_module_info {
	uint32_t index;
	const char *name;
	const char *argument;
	uint32_t n_used;
	pa_proplist *proplist;
} pa_module_info;

typedef struct pa_server_info {
	const char *server_version;
	const char *server_name;
	const char *default_sink_name;
	const char *default_source_name;
} pa_server_info;

typedef struct pa_ext_stream_restore_info {
	const char *name;
	pa_channel_map channel_map;
	pa_cvolume volume;
	const char *device;
	int mute;
} pa_ext_stream_restore_info;

/* The connection. */

typedef enum pa_context_state {
	PA_CONTEXT_UNCONNECTED,
	PA_CONTEXT_CONNECTING,
	PA_CONTEXT_AUTHORIZING,
	PA_CONTEXT_SETTING_NAME,
	PA_CONTEXT_READY,
	PA_CONTEXT_FAILED,
	PA_CONTEXT_TERMINATED,
} pa_context_state_t;

#define PA_CONTEXT_IS_GOOD(state) ((state) >= PA_CONTEXT_CONNECTING && (state) <= PA_CONTEXT_READY)

typedef enum pa_context_flags {
	PA_CONTEXT_NOFLAGS = 0,
	PA_CONTEXT_NOFAIL = 2,
} pa_context_flags_t;

typedef enum pa_subscription_mask {
	PA_SUBSCRIPTION_MASK_SINK = 0x1,
	PA_SUBSCRIPTION_MASK_SOURCE = 0x2,
	PA_SUBSCRIPTION_MASK_SINK_INPUT = 0x4,
	PA_SUBSCRIPTION_MASK_SOURCE_OUTPUT = 0x8,
	PA_SUBSCRIPTION_MASK_MODULE = 0x10,
	PA_SUBSCRIPTION_MASK_CLIENT = 0x20,
	PA_SUBSCRIPTION_MASK_SERVER = 0x80,
	PA_SUBSCRIPTION_MASK_CARD = 0x200,
} pa_subscription_mask_t;

typedef enum pa_subscription_event_type {
	PA_SUBSCRIPTION_EVENT_SINK = 0x0,
	PA_SUBSCRIPTION_EVENT_SOURCE = 0x1,
	PA_SUBSCRIPTION_EVENT_SINK_INPUT = 0x2,
	PA_SUBSCRIPTION_EVENT_SOURCE_OUTPUT = 0x3,
	PA_SUBSCRIPTION_EVENT_MODULE = 0x4,
	PA_SUBSCRIPTION_EVENT_CLIENT = 0x5,
	PA_SUBSCRIPTION_EVENT_SERVER = 0x7,
	PA_SUBSCRIPTION_EVENT_CARD = 0x9,
	PA_SUBSCRIPTION_EVENT_FACILITY_MASK = 0xf,
	PA_SUBSCRIPTION_EVENT_NEW = 0x0,
	PA_SUBSCRIPTION_EVENT_CHANGE = 0x10,
	PA_SUBSCRIPTION_EVENT_REMOVE = 0x20,
	PA_SUBSCRIPTION_EVENT_TYPE_MASK = 0x30,
} pa_subscription_event_type_t;

typedef enum pa_update_mode {
	PA_UPDATE_SET,
	PA_UPDATE_MERGE,
	PA_UPDATE_REPLACE,
} pa_update_mode_t;

typedef void (*pa_context_notify_cb_t)(pa_context *, void *);
typedef void (*pa_context_success_cb_t)(pa_context *, int, void *);
typedef void (*pa_context_index_cb_t)(pa_context *, uint32_t, void *);
typedef void (*pa_context_subscribe_cb_t)(pa_context *, pa_subscription_event_type_t, uint32_t, void *);
typedef void (*pa_sink_info_cb_t)(pa_context *, const pa_sink_info *, int, void *);
typedef void (*pa_source_info_cb_t)(pa_context *, const pa_source_info *, int, void *);
typedef void (*pa_sink_input_info_cb_t)(pa_context *, const pa_sink_input_info *, int, void *);
typedef void (*pa_source_output_info_cb_t)(pa_context *, const pa_source_output_info *, int, void *);
typedef void (*pa_client_info_cb_t)(pa_context *, const pa_client_info *, int, void *);
typedef void (*pa_card_info_cb_t)(pa_context *, const pa_card_info *, int, void *);
typedef void (*pa_module_info_cb_t)(pa_context *, const pa_module_info *, int, void *);
typedef void (*pa_server_info_cb_t)(pa_context *, const pa_server_info *, void *);
typedef void (*pa_ext_stream_restore_read_cb_t)(pa_context *, const pa_ext_stream_restore_info *, int, void *);
typedef void (*pa_ext_stream_restore_subscribe_cb_t)(pa_context *, void *);

pa_glib_mainloop *pa_glib_mainloop_new(void *context);
void pa_glib_mainloop_free(pa_glib_mainloop *loop);
pa_mainloop_api *pa_glib_mainloop_get_api(pa_glib_mainloop *loop);

pa_context *pa_context_new_with_proplist(pa_mainloop_api *loop, const char *name, const pa_proplist *list);
void pa_context_unref(pa_context *context);
int pa_context_connect(pa_context *context, const char *server, pa_context_flags_t flags, const pa_spawn_api *api);
pa_context_state_t pa_context_get_state(const pa_context *context);
int pa_context_errno(const pa_context *context);
const char *pa_strerror(int error);
void pa_context_set_state_callback(pa_context *context, pa_context_notify_cb_t callback, void *data);
void pa_context_set_subscribe_callback(pa_context *context, pa_context_subscribe_cb_t callback, void *data);
pa_operation *pa_context_subscribe(pa_context *context, pa_subscription_mask_t mask, pa_context_success_cb_t callback, void *data);
void pa_operation_unref(pa_operation *operation);

pa_operation *pa_context_get_server_info(pa_context *context, pa_server_info_cb_t callback, void *data);
pa_operation *pa_context_get_sink_info_list(pa_context *context, pa_sink_info_cb_t callback, void *data);
pa_operation *pa_context_get_sink_info_by_index(pa_context *context, uint32_t index, pa_sink_info_cb_t callback, void *data);
pa_operation *pa_context_get_source_info_list(pa_context *context, pa_source_info_cb_t callback, void *data);
pa_operation *pa_context_get_source_info_by_index(pa_context *context, uint32_t index, pa_source_info_cb_t callback, void *data);
pa_operation *pa_context_get_sink_input_info_list(pa_context *context, pa_sink_input_info_cb_t callback, void *data);
pa_operation *pa_context_get_sink_input_info(pa_context *context, uint32_t index, pa_sink_input_info_cb_t callback, void *data);
pa_operation *pa_context_get_source_output_info_list(pa_context *context, pa_source_output_info_cb_t callback, void *data);
pa_operation *pa_context_get_source_output_info(pa_context *context, uint32_t index, pa_source_output_info_cb_t callback, void *data);
pa_operation *pa_context_get_client_info_list(pa_context *context, pa_client_info_cb_t callback, void *data);
pa_operation *pa_context_get_client_info(pa_context *context, uint32_t index, pa_client_info_cb_t callback, void *data);
pa_operation *pa_context_get_card_info_list(pa_context *context, pa_card_info_cb_t callback, void *data);
pa_operation *pa_context_get_card_info_by_index(pa_context *context, uint32_t index, pa_card_info_cb_t callback, void *data);
pa_operation *pa_context_get_module_info_list(pa_context *context, pa_module_info_cb_t callback, void *data);

pa_operation *pa_context_set_sink_volume_by_index(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_sink_mute_by_index(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_sink_input_volume(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_sink_input_mute(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_default_sink(pa_context *context, const char *name, pa_context_success_cb_t callback, void *data);

/* Everything from here on fails: there is one way out, no way in, and nothing to load. */

pa_operation *pa_context_set_sink_port_by_index(pa_context *context, uint32_t index, const char *port, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_move_sink_input_by_index(pa_context *context, uint32_t index, uint32_t sink, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_default_source(pa_context *context, const char *name, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_source_volume_by_index(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_source_mute_by_index(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_source_port_by_index(pa_context *context, uint32_t index, const char *port, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_source_output_volume(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_source_output_mute(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_move_source_output_by_index(pa_context *context, uint32_t index, uint32_t source, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_set_card_profile_by_index(pa_context *context, uint32_t index, const char *profile, pa_context_success_cb_t callback, void *data);
pa_operation *pa_context_load_module(pa_context *context, const char *name, const char *argument, pa_context_index_cb_t callback, void *data);
pa_operation *pa_context_unload_module(pa_context *context, uint32_t index, pa_context_success_cb_t callback, void *data);

pa_operation *pa_ext_stream_restore_read(pa_context *context, pa_ext_stream_restore_read_cb_t callback, void *data);
pa_operation *pa_ext_stream_restore_write(pa_context *context, pa_update_mode_t mode, const pa_ext_stream_restore_info *info, unsigned count, int apply, pa_context_success_cb_t callback, void *data);
pa_operation *pa_ext_stream_restore_subscribe(pa_context *context, int enable, pa_context_success_cb_t callback, void *data);
void pa_ext_stream_restore_set_subscribe_cb(pa_context *context, pa_ext_stream_restore_subscribe_cb_t callback, void *data);

/* Nobody gets a stream, so these are only here to compile what would use one. */

typedef enum pa_sample_format {
	PA_SAMPLE_S16LE = 3,
	PA_SAMPLE_FLOAT32 = 5,
} pa_sample_format_t;

typedef struct pa_sample_spec {
	pa_sample_format_t format;
	uint32_t rate;
	uint8_t channels;
} pa_sample_spec;

typedef struct pa_buffer_attr {
	uint32_t maxlength;
	uint32_t tlength;
	uint32_t prebuf;
	uint32_t minreq;
	uint32_t fragsize;
} pa_buffer_attr;

typedef enum pa_stream_state {
	PA_STREAM_UNCONNECTED,
	PA_STREAM_CREATING,
	PA_STREAM_READY,
	PA_STREAM_FAILED,
	PA_STREAM_TERMINATED,
} pa_stream_state_t;

typedef enum pa_stream_flags {
	PA_STREAM_INTERPOLATE_TIMING = 0x2,
	PA_STREAM_DONT_MOVE = 0x200,
	PA_STREAM_PEAK_DETECT = 0x800,
	PA_STREAM_ADJUST_LATENCY = 0x2000,
} pa_stream_flags_t;

typedef enum pa_seek_mode {
	PA_SEEK_RELATIVE = 0,
} pa_seek_mode_t;

typedef void (*pa_stream_notify_cb_t)(pa_stream *, void *);
typedef void (*pa_stream_success_cb_t)(pa_stream *, int, void *);
typedef void (*pa_stream_request_cb_t)(pa_stream *, size_t, void *);
typedef void (*pa_free_cb_t)(void *);

pa_stream *pa_stream_new(pa_context *context, const char *name, const pa_sample_spec *format, const pa_channel_map *map);
void pa_stream_unref(pa_stream *stream);
pa_stream_state_t pa_stream_get_state(const pa_stream *stream);
int pa_stream_is_suspended(const pa_stream *stream);
int pa_stream_connect_record(pa_stream *stream, const char *source, const pa_buffer_attr *buffer, pa_stream_flags_t flags);
int pa_stream_connect_playback(pa_stream *stream, const char *sink, const pa_buffer_attr *buffer, pa_stream_flags_t flags, const pa_cvolume *volume, pa_stream *with);
int pa_stream_disconnect(pa_stream *stream);
int pa_stream_peek(pa_stream *stream, const void **data, size_t *length);
int pa_stream_drop(pa_stream *stream);
int pa_stream_write(pa_stream *stream, const void *data, size_t length, pa_free_cb_t done, int64_t offset, pa_seek_mode_t seek);
int pa_stream_set_monitor_stream(pa_stream *stream, uint32_t input);
pa_operation *pa_stream_cork(pa_stream *stream, int stop, pa_stream_success_cb_t callback, void *data);
pa_operation *pa_stream_drain(pa_stream *stream, pa_stream_success_cb_t callback, void *data);
void pa_stream_set_state_callback(pa_stream *stream, pa_stream_notify_cb_t callback, void *data);
void pa_stream_set_suspended_callback(pa_stream *stream, pa_stream_notify_cb_t callback, void *data);
void pa_stream_set_read_callback(pa_stream *stream, pa_stream_request_cb_t callback, void *data);
void pa_stream_set_write_callback(pa_stream *stream, pa_stream_request_cb_t callback, void *data);

#ifdef __cplusplus
}
#endif
