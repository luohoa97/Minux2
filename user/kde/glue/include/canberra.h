/* Stands in for libcanberra, which plays short sounds. Here it always says that it can't. */
#pragma once

#define CA_SUCCESS 0
#define CA_ERROR_NODRIVER (-5)
#define CA_PROP_EVENT_ID "event.id"
#define CA_PROP_EVENT_DESCRIPTION "event.description"
#define CA_PROP_MEDIA_NAME "media.name"
#define CA_PROP_MEDIA_ROLE "media.role"
#define CA_PROP_MEDIA_FILENAME "media.filename"
#define CA_PROP_APPLICATION_NAME "application.name"
#define CA_PROP_APPLICATION_ID "application.id"
#define CA_PROP_APPLICATION_ICON_NAME "application.icon_name"
#define CA_PROP_CANBERRA_XDG_THEME_NAME "canberra.xdg-theme.name"
#define CA_PROP_CANBERRA_ENABLE "canberra.enable"
#define CA_PROP_CANBERRA_FORCE_CHANNEL "canberra.force_channel"
#define CA_PROP_CANBERRA_CACHE_CONTROL "canberra.cache-control"

typedef struct ca_context ca_context;
typedef struct ca_proplist ca_proplist;

#define ca_context_create(context) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_set_driver(context, name) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_change_device(context, name) ((void)(context), (void)(name), CA_ERROR_NODRIVER)
#define ca_context_playing(context, id, playing) ((void)(context), (void)(playing), CA_ERROR_NODRIVER)
#define ca_context_cancel(context, id) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_cache(context, ...) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_play(context, id, ...) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_change_props(context, ...) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_play_full(context, id, list, callback, data) ((void)(context), (void)(list), CA_ERROR_NODRIVER)
#define ca_context_destroy(context) ((void)(context), CA_SUCCESS)
#define ca_proplist_create(list) ((void)(list), CA_ERROR_NODRIVER)
#define ca_proplist_sets(list, key, value) ((void)(list), (void)(value), CA_ERROR_NODRIVER)
#define ca_proplist_destroy(list) ((void)(list), CA_SUCCESS)
#define ca_strerror(error) ((void)(error), "there is no sound")
