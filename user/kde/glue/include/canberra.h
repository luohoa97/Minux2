/* Stands in for libcanberra, which plays short sounds. Here it always says that it can't. */
#pragma once

#define CA_SUCCESS 0
#define CA_ERROR_NODRIVER (-5)
#define CA_PROP_EVENT_ID "event.id"
#define CA_PROP_MEDIA_FILENAME "media.filename"
#define CA_PROP_APPLICATION_NAME "application.name"
#define CA_PROP_APPLICATION_ID "application.id"
#define CA_PROP_APPLICATION_ICON_NAME "application.icon_name"
#define CA_PROP_CANBERRA_XDG_THEME_NAME "canberra.xdg-theme.name"
#define CA_PROP_CANBERRA_CACHE_CONTROL "canberra.cache-control"

typedef struct ca_context ca_context;
typedef struct ca_proplist ca_proplist;

#define ca_context_create(context) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_change_props(context, ...) ((void)(context), CA_ERROR_NODRIVER)
#define ca_context_play_full(context, id, list, callback, data) ((void)(context), (void)(list), CA_ERROR_NODRIVER)
#define ca_context_destroy(context) ((void)(context), CA_SUCCESS)
#define ca_proplist_create(list) ((void)(list), CA_ERROR_NODRIVER)
#define ca_proplist_sets(list, key, value) ((void)(list), (void)(value), CA_ERROR_NODRIVER)
#define ca_proplist_destroy(list) ((void)(list), CA_SUCCESS)
#define ca_strerror(error) ((void)(error), "there is no sound")
