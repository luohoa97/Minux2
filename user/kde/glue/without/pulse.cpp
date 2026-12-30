// Stands in for PulseAudio's client library. KDE's volume control sees one device, which is
// everything together, and a stream for each program that plays. `minux/volume.h` changes them.
//
// All questions have an answer at once, so the callbacks run before the functions return. The
// sound service doesn't say when something changes, so this looks twice a second.
//
// The service forgets the volume when the computer turns off. This keeps it with Plasma's own
// settings.

#include <QMap>
#include <QObject>
#include <QSettings>
#include <QStandardPaths>
#include <QTimer>

#include <minux/volume.h>
#include <pulse/pulseaudio.h>

#include <algorithm>
#include <cerrno>
#include <cmath>
#include <optional>
#include <utility>

struct pa_proplist {
    QMap<QByteArray, QByteArray> all;
};

namespace
{
constexpr uint32_t DEVICE = 0;
constexpr char DEVICE_NAME[] = "minux";
// PA_SINK_HARDWARE. Plasma hides those without it.
constexpr uint32_t HARDWARE = 4;
constexpr int LOOK_EVERY = 500;
constexpr int SAVE_AFTER = 1000;

// Nobody looks into one. It only says that something worked.
char done;
pa_operation *const DONE = reinterpret_cast<pa_operation *>(&done);

struct Program {
    unsigned level;
    bool muted;
    QByteArray name;

    bool operator==(const Program &) const = default;
};

pa_cvolume volumeOf(unsigned level)
{
    pa_cvolume volume = {};
    volume.channels = 1;
    volume.values[0] = level;
    return volume;
}

// The service can't change the left and the right side on their own, so there is only one.
pa_channel_map oneChannel()
{
    pa_channel_map map = {};
    map.channels = 1;
    map.map[0] = PA_CHANNEL_POSITION_MONO;
    return map;
}
}

struct pa_context : QObject {
    pa_context_state_t state = PA_CONTEXT_UNCONNECTED;
    pa_context_notify_cb_t stateChanged = nullptr;
    void *stateData = nullptr;
    pa_context_subscribe_cb_t changed = nullptr;
    void *changedData = nullptr;

    QTimer look;
    QTimer save;
    QSettings settings;

    /// Nothing while there is no sound card.
    std::optional<Program> everything;
    // By PulseAudio's numbers, which are half as long as the service's.
    QMap<uint32_t, Program> programs;
    unsigned long changes = 0;
    bool isNew = true;

    pa_context()
        : settings(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation) + QStringLiteral("/minux-volume"), QSettings::IniFormat)
    {
        look.setInterval(LOOK_EVERY);
        connect(&look, &QTimer::timeout, this, &pa_context::update);
        save.setInterval(SAVE_AFTER);
        save.setSingleShot(true);
        connect(&save, &QTimer::timeout, this, &pa_context::write);
    }

    ~pa_context() override
    {
        if (save.isActive())
            write();
    }

    void write()
    {
        if (!everything)
            return;
        settings.setValue("level", everything->level);
        settings.setValue("muted", everything->muted);
        settings.sync();
    }

    void restore()
    {
        const unsigned level = settings.value("level", MINUX_VOLUME_FULL).toUInt();
        minux_volume_change(MINUX_VOLUME_EVERYTHING, level, settings.value("muted", false).toBool());
    }

    void setState(pa_context_state_t next)
    {
        state = next;
        if (stateChanged)
            stateChanged(this, stateData);
    }

    void tell(int what, int how, uint32_t index)
    {
        if (changed)
            changed(this, static_cast<pa_subscription_event_type_t>(what | how), index, changedData);
    }

    // Finds out what there is now. Returns false if that didn't work, and then nothing changed.
    bool collect(std::optional<Program> &device, QMap<uint32_t, Program> &playing)
    {
        minux_volume found;
        if (minux_volume_look(0, &found) != 0)
            return errno == ENODEV;
        if (isNew || found.changes < changes) {
            // The service just started, or this did.
            restore();
            isNew = false;
            if (minux_volume_look(0, &found) != 0)
                return errno == ENODEV;
        }
        changes = found.changes;
        device = Program{found.level, found.muted != 0, {}};
        for (unsigned place = 1; minux_volume_look(place, &found) == 0; ++place) {
            if (found.number != 0)
                playing.insert(uint32_t(found.number), Program{found.level, found.muted != 0, found.name});
        }
        return true;
    }

    void update()
    {
        // Mostly, nothing happened.
        minux_volume first;
        if (!isNew && everything && minux_volume_look(0, &first) == 0 && first.changes == changes)
            return;
        std::optional<Program> device;
        QMap<uint32_t, Program> playing;
        if (!collect(device, playing))
            return;

        const auto deviceBefore = std::exchange(everything, device);
        const auto before = std::exchange(programs, playing);
        if (deviceBefore != device) {
            const int how = !device ? PA_SUBSCRIPTION_EVENT_REMOVE : deviceBefore ? PA_SUBSCRIPTION_EVENT_CHANGE : PA_SUBSCRIPTION_EVENT_NEW;
            tell(PA_SUBSCRIPTION_EVENT_SINK, how, DEVICE);
            if (how != PA_SUBSCRIPTION_EVENT_CHANGE)
                tell(PA_SUBSCRIPTION_EVENT_SERVER, PA_SUBSCRIPTION_EVENT_CHANGE, PA_INVALID_INDEX);
        }
        for (auto it = before.begin(); it != before.end(); ++it) {
            if (!playing.contains(it.key())) {
                tell(PA_SUBSCRIPTION_EVENT_SINK_INPUT, PA_SUBSCRIPTION_EVENT_REMOVE, it.key());
                tell(PA_SUBSCRIPTION_EVENT_CLIENT, PA_SUBSCRIPTION_EVENT_REMOVE, it.key());
            }
        }
        for (auto it = playing.begin(); it != playing.end(); ++it) {
            const auto old = before.find(it.key());
            if (old == before.end()) {
                tell(PA_SUBSCRIPTION_EVENT_CLIENT, PA_SUBSCRIPTION_EVENT_NEW, it.key());
                tell(PA_SUBSCRIPTION_EVENT_SINK_INPUT, PA_SUBSCRIPTION_EVENT_NEW, it.key());
            } else if (*old != *it) {
                tell(PA_SUBSCRIPTION_EVENT_SINK_INPUT, PA_SUBSCRIPTION_EVENT_CHANGE, it.key());
            }
        }
    }

    pa_operation *change(unsigned long number, Program *program, std::optional<unsigned> level, std::optional<bool> muted)
    {
        if (!program)
            return nullptr;
        // Several changes can come before the next look, and each keeps what the others did.
        program->level = level.value_or(program->level);
        program->muted = muted.value_or(program->muted);
        if (minux_volume_change(number, program->level, program->muted) != 0)
            return nullptr;
        if (number == MINUX_VOLUME_EVERYTHING)
            save.start();
        // The caller still works with the old one.
        QTimer::singleShot(0, this, [this, number] {
            if (number == MINUX_VOLUME_EVERYTHING)
                tell(PA_SUBSCRIPTION_EVENT_SINK, PA_SUBSCRIPTION_EVENT_CHANGE, DEVICE);
            else if (programs.contains(uint32_t(number)))
                tell(PA_SUBSCRIPTION_EVENT_SINK_INPUT, PA_SUBSCRIPTION_EVENT_CHANGE, uint32_t(number));
        });
        return DONE;
    }

    Program *device(uint32_t index)
    {
        return index == DEVICE && everything ? &*everything : nullptr;
    }

    Program *program(uint32_t index)
    {
        const auto it = programs.find(index);
        return it == programs.end() ? nullptr : &*it;
    }

    void sendDevice(pa_sink_info_cb_t callback, void *data)
    {
        if (!everything)
            return;
        pa_proplist list;
        pa_sink_info info = {};
        info.name = DEVICE_NAME;
        info.description = "Speakers";
        info.index = DEVICE;
        info.channel_map = oneChannel();
        info.volume = volumeOf(everything->level);
        info.mute = everything->muted;
        // There is no way to listen, so there is no meter that moves with the sound.
        info.monitor_source = PA_INVALID_INDEX;
        info.flags = HARDWARE;
        info.proplist = &list;
        info.base_volume = PA_VOLUME_NORM;
        info.card = PA_INVALID_INDEX;
        callback(this, &info, 0, data);
    }

    static pa_proplist describe(const Program &program)
    {
        pa_proplist list;
        list.all.insert(PA_PROP_APPLICATION_NAME, program.name);
        // Programs and their icons mostly have the same name.
        list.all.insert(PA_PROP_APPLICATION_ICON_NAME, program.name);
        return list;
    }

    void sendProgram(uint32_t index, pa_sink_input_info_cb_t callback, void *data)
    {
        const Program *found = program(index);
        if (!found)
            return;
        const Program copy = *found;
        pa_proplist list = describe(copy);
        pa_sink_input_info info = {};
        info.index = index;
        info.name = copy.name.constData();
        info.client = index;
        info.sink = DEVICE;
        info.channel_map = oneChannel();
        info.volume = volumeOf(copy.level);
        info.mute = copy.muted;
        info.proplist = &list;
        info.has_volume = 1;
        info.volume_writable = 1;
        callback(this, &info, 0, data);
    }

    void sendClient(uint32_t index, pa_client_info_cb_t callback, void *data)
    {
        const Program *found = program(index);
        if (!found)
            return;
        const Program copy = *found;
        pa_proplist list = describe(copy);
        pa_client_info info = {};
        info.index = index;
        info.name = copy.name.constData();
        info.proplist = &list;
        callback(this, &info, 0, data);
    }
};

extern "C" {

pa_cvolume *pa_cvolume_init(pa_cvolume *volume)
{
    *volume = {};
    return volume;
}

pa_volume_t pa_cvolume_max(const pa_cvolume *volume)
{
    return volume->channels ? *std::max_element(volume->values, volume->values + volume->channels) : 0;
}

int pa_cvolume_equal(const pa_cvolume *a, const pa_cvolume *b)
{
    return a->channels == b->channels && std::equal(a->values, a->values + a->channels, b->values);
}

int pa_channel_map_equal(const pa_channel_map *a, const pa_channel_map *b)
{
    return a->channels == b->channels && std::equal(a->map, a->map + a->channels, b->map);
}

const char *pa_channel_position_to_string(pa_channel_position_t)
{
    return "mono";
}

const char *pa_channel_position_to_pretty_string(pa_channel_position_t)
{
    return "Mono";
}

pa_volume_t pa_sw_volume_from_linear(double factor)
{
    return factor <= 0 ? 0 : pa_volume_t(std::lround(std::cbrt(factor) * PA_VOLUME_NORM));
}

pa_proplist *pa_proplist_new()
{
    return new pa_proplist;
}

void pa_proplist_free(pa_proplist *list)
{
    delete list;
}

int pa_proplist_sets(pa_proplist *list, const char *key, const char *value)
{
    list->all.insert(key, value);
    return 0;
}

const char *pa_proplist_gets(const pa_proplist *list, const char *key)
{
    const auto it = list->all.constFind(key);
    return it == list->all.constEnd() ? nullptr : it->constData();
}

const char *pa_proplist_iterate(const pa_proplist *list, void **state)
{
    // The state is how many it had already.
    auto seen = reinterpret_cast<uintptr_t>(*state);
    if (seen >= size_t(list->all.size()))
        return nullptr;
    *state = reinterpret_cast<void *>(seen + 1);
    return std::next(list->all.constBegin(), qsizetype(seen)).key().constData();
}

pa_glib_mainloop *pa_glib_mainloop_new(void *)
{
    // Qt's own loop does all the work.
    return reinterpret_cast<pa_glib_mainloop *>(DONE);
}

void pa_glib_mainloop_free(pa_glib_mainloop *)
{
}

pa_mainloop_api *pa_glib_mainloop_get_api(pa_glib_mainloop *loop)
{
    return reinterpret_cast<pa_mainloop_api *>(loop);
}

pa_context *pa_context_new_with_proplist(pa_mainloop_api *, const char *, const pa_proplist *)
{
    return new pa_context;
}

void pa_context_unref(pa_context *context)
{
    // One of its callbacks can be what called this.
    context->look.stop();
    context->stateChanged = nullptr;
    context->changed = nullptr;
    context->deleteLater();
}

int pa_context_connect(pa_context *context, const char *, pa_context_flags_t, const pa_spawn_api *)
{
    context->state = PA_CONTEXT_CONNECTING;
    QTimer::singleShot(0, context, [context] {
        minux_volume found;
        if (minux_volume_look(0, &found) != 0 && errno == EPERM) {
            // Other programs of KDE have this inside too.
            context->setState(PA_CONTEXT_FAILED);
            return;
        }
        context->update();
        context->setState(PA_CONTEXT_READY);
        context->look.start();
    });
    return 0;
}

pa_context_state_t pa_context_get_state(const pa_context *context)
{
    return context->state;
}

int pa_context_errno(const pa_context *)
{
    return 0;
}

const char *pa_strerror(int)
{
    return "Minux can't do that";
}

void pa_context_set_state_callback(pa_context *context, pa_context_notify_cb_t callback, void *data)
{
    context->stateChanged = callback;
    context->stateData = data;
}

void pa_context_set_subscribe_callback(pa_context *context, pa_context_subscribe_cb_t callback, void *data)
{
    context->changed = callback;
    context->changedData = data;
}

pa_operation *pa_context_subscribe(pa_context *, pa_subscription_mask_t, pa_context_success_cb_t, void *)
{
    return DONE;
}

void pa_operation_unref(pa_operation *)
{
}

pa_operation *pa_context_get_server_info(pa_context *context, pa_server_info_cb_t callback, void *data)
{
    pa_server_info info = {};
    info.server_version = "17.0";
    info.server_name = "Minux";
    info.default_sink_name = context->everything ? DEVICE_NAME : nullptr;
    callback(context, &info, data);
    return DONE;
}

pa_operation *pa_context_get_sink_info_list(pa_context *context, pa_sink_info_cb_t callback, void *data)
{
    context->sendDevice(callback, data);
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_sink_info_by_index(pa_context *context, uint32_t, pa_sink_info_cb_t callback, void *data)
{
    return pa_context_get_sink_info_list(context, callback, data);
}

pa_operation *pa_context_get_source_info_list(pa_context *context, pa_source_info_cb_t callback, void *data)
{
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_source_info_by_index(pa_context *context, uint32_t, pa_source_info_cb_t callback, void *data)
{
    return pa_context_get_source_info_list(context, callback, data);
}

pa_operation *pa_context_get_sink_input_info_list(pa_context *context, pa_sink_input_info_cb_t callback, void *data)
{
    const auto all = context->programs.keys();
    for (const uint32_t index : all)
        context->sendProgram(index, callback, data);
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_sink_input_info(pa_context *context, uint32_t index, pa_sink_input_info_cb_t callback, void *data)
{
    context->sendProgram(index, callback, data);
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_source_output_info_list(pa_context *context, pa_source_output_info_cb_t callback, void *data)
{
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_source_output_info(pa_context *context, uint32_t, pa_source_output_info_cb_t callback, void *data)
{
    return pa_context_get_source_output_info_list(context, callback, data);
}

pa_operation *pa_context_get_client_info_list(pa_context *context, pa_client_info_cb_t callback, void *data)
{
    const auto all = context->programs.keys();
    for (const uint32_t index : all)
        context->sendClient(index, callback, data);
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_client_info(pa_context *context, uint32_t index, pa_client_info_cb_t callback, void *data)
{
    context->sendClient(index, callback, data);
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_card_info_list(pa_context *context, pa_card_info_cb_t callback, void *data)
{
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_get_card_info_by_index(pa_context *context, uint32_t, pa_card_info_cb_t callback, void *data)
{
    return pa_context_get_card_info_list(context, callback, data);
}

pa_operation *pa_context_get_module_info_list(pa_context *context, pa_module_info_cb_t callback, void *data)
{
    callback(context, nullptr, 1, data);
    return DONE;
}

pa_operation *pa_context_set_sink_volume_by_index(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t, void *)
{
    return context->change(MINUX_VOLUME_EVERYTHING, context->device(index), pa_cvolume_max(volume), {});
}

pa_operation *pa_context_set_sink_mute_by_index(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t, void *)
{
    return context->change(MINUX_VOLUME_EVERYTHING, context->device(index), {}, mute != 0);
}

pa_operation *pa_context_set_sink_input_volume(pa_context *context, uint32_t index, const pa_cvolume *volume, pa_context_success_cb_t, void *)
{
    return context->change(index, context->program(index), pa_cvolume_max(volume), {});
}

pa_operation *pa_context_set_sink_input_mute(pa_context *context, uint32_t index, int mute, pa_context_success_cb_t, void *)
{
    return context->change(index, context->program(index), {}, mute != 0);
}

pa_operation *pa_context_set_default_sink(pa_context *, const char *, pa_context_success_cb_t, void *)
{
    // There is only one.
    return DONE;
}

#define FAILS(name, ...)                                                                                                                                       \
    pa_operation *name(__VA_ARGS__)                                                                                                                            \
    {                                                                                                                                                          \
        return nullptr;                                                                                                                                        \
    }

FAILS(pa_context_set_sink_port_by_index, pa_context *, uint32_t, const char *, pa_context_success_cb_t, void *)
FAILS(pa_context_move_sink_input_by_index, pa_context *, uint32_t, uint32_t, pa_context_success_cb_t, void *)
FAILS(pa_context_set_default_source, pa_context *, const char *, pa_context_success_cb_t, void *)
FAILS(pa_context_set_source_volume_by_index, pa_context *, uint32_t, const pa_cvolume *, pa_context_success_cb_t, void *)
FAILS(pa_context_set_source_mute_by_index, pa_context *, uint32_t, int, pa_context_success_cb_t, void *)
FAILS(pa_context_set_source_port_by_index, pa_context *, uint32_t, const char *, pa_context_success_cb_t, void *)
FAILS(pa_context_set_source_output_volume, pa_context *, uint32_t, const pa_cvolume *, pa_context_success_cb_t, void *)
FAILS(pa_context_set_source_output_mute, pa_context *, uint32_t, int, pa_context_success_cb_t, void *)
FAILS(pa_context_move_source_output_by_index, pa_context *, uint32_t, uint32_t, pa_context_success_cb_t, void *)
FAILS(pa_context_set_card_profile_by_index, pa_context *, uint32_t, const char *, pa_context_success_cb_t, void *)
FAILS(pa_context_load_module, pa_context *, const char *, const char *, pa_context_index_cb_t, void *)
FAILS(pa_context_unload_module, pa_context *, uint32_t, pa_context_success_cb_t, void *)
FAILS(pa_ext_stream_restore_read, pa_context *, pa_ext_stream_restore_read_cb_t, void *)
FAILS(pa_ext_stream_restore_write, pa_context *, pa_update_mode_t, const pa_ext_stream_restore_info *, unsigned, int, pa_context_success_cb_t, void *)
FAILS(pa_ext_stream_restore_subscribe, pa_context *, int, pa_context_success_cb_t, void *)
FAILS(pa_stream_cork, pa_stream *, int, pa_stream_success_cb_t, void *)
FAILS(pa_stream_drain, pa_stream *, pa_stream_success_cb_t, void *)

void pa_ext_stream_restore_set_subscribe_cb(pa_context *, pa_ext_stream_restore_subscribe_cb_t, void *)
{
}

pa_stream *pa_stream_new(pa_context *, const char *, const pa_sample_spec *, const pa_channel_map *)
{
    return nullptr;
}

// Nobody has a stream to call these with.
void pa_stream_unref(pa_stream *) { }
pa_stream_state_t pa_stream_get_state(const pa_stream *) { return PA_STREAM_FAILED; }
int pa_stream_is_suspended(const pa_stream *) { return 1; }
int pa_stream_connect_record(pa_stream *, const char *, const pa_buffer_attr *, pa_stream_flags_t) { return -1; }
int pa_stream_connect_playback(pa_stream *, const char *, const pa_buffer_attr *, pa_stream_flags_t, const pa_cvolume *, pa_stream *) { return -1; }
int pa_stream_disconnect(pa_stream *) { return -1; }
int pa_stream_peek(pa_stream *, const void **, size_t *) { return -1; }
int pa_stream_drop(pa_stream *) { return -1; }
int pa_stream_write(pa_stream *, const void *, size_t, pa_free_cb_t, int64_t, pa_seek_mode_t) { return -1; }
int pa_stream_set_monitor_stream(pa_stream *, uint32_t) { return -1; }
void pa_stream_set_state_callback(pa_stream *, pa_stream_notify_cb_t, void *) { }
void pa_stream_set_suspended_callback(pa_stream *, pa_stream_notify_cb_t, void *) { }
void pa_stream_set_read_callback(pa_stream *, pa_stream_request_cb_t, void *) { }
void pa_stream_set_write_callback(pa_stream *, pa_stream_request_cb_t, void *) { }
}
