// OBSControl : découverte de tout ce qu'OBS sait faire.
//
// obs-websocket permet de lire les réglages d'une source, mais pas de savoir quels réglages
// existent. Ces requêtes exposent le schéma complet (propriétés, valeurs possibles, limites),
// ce qui permet à Claude de configurer n'importe quelle source, y compris celles d'un plugin tiers.
#include "plugin.hpp"

#include <windows.h>
#include <objbase.h>

#include <string>

namespace oc::introspect {
namespace {

// Certaines sources (webcams, périphériques audio) énumèrent via COM depuis le thread appelant.
struct ComScope {
	HRESULT result;
	ComScope() : result(CoInitializeEx(nullptr, COINIT_MULTITHREADED)) {}
	~ComScope()
	{
		if (SUCCEEDED(result))
			CoUninitialize();
	}
};

struct PropertiesHolder {
	obs_properties_t *props;
	explicit PropertiesHolder(obs_properties_t *p) : props(p) {}
	~PropertiesHolder() { obs_properties_destroy(props); }
	PropertiesHolder(const PropertiesHolder &) = delete;
	PropertiesHolder &operator=(const PropertiesHolder &) = delete;
};

const char *propertyTypeName(enum obs_property_type type)
{
	switch (type) {
	case OBS_PROPERTY_BOOL:
		return "bool";
	case OBS_PROPERTY_INT:
		return "int";
	case OBS_PROPERTY_FLOAT:
		return "float";
	case OBS_PROPERTY_TEXT:
		return "text";
	case OBS_PROPERTY_PATH:
		return "path";
	case OBS_PROPERTY_LIST:
		return "list";
	case OBS_PROPERTY_COLOR:
		return "color";
	case OBS_PROPERTY_BUTTON:
		return "button";
	case OBS_PROPERTY_FONT:
		return "font";
	case OBS_PROPERTY_EDITABLE_LIST:
		return "editable_list";
	case OBS_PROPERTY_FRAME_RATE:
		return "frame_rate";
	case OBS_PROPERTY_GROUP:
		return "group";
	case OBS_PROPERTY_COLOR_ALPHA:
		return "color_alpha";
	default:
		return "invalid";
	}
}

void describeProperties(obs_properties_t *props, obs_data_array_t *out);

void describeList(obs_property_t *prop, obs_data_t *item)
{
	const enum obs_combo_format format = obs_property_list_format(prop);
	const char *formatName = "string";
	if (format == OBS_COMBO_FORMAT_INT)
		formatName = "int";
	else if (format == OBS_COMBO_FORMAT_FLOAT)
		formatName = "float";
	else if (format == OBS_COMBO_FORMAT_BOOL)
		formatName = "bool";
	obs_data_set_string(item, "valueFormat", formatName);
	obs_data_set_bool(item, "editable", obs_property_list_type(prop) == OBS_COMBO_TYPE_EDITABLE);

	OBSDataArrayAutoRelease options = obs_data_array_create();
	const size_t count = obs_property_list_item_count(prop);
	for (size_t i = 0; i < count; i++) {
		OBSDataAutoRelease option = obs_data_create();
		obs_data_set_string(option, "label", obs_property_list_item_name(prop, i));
		obs_data_set_bool(option, "disabled", obs_property_list_item_disabled(prop, i));
		switch (format) {
		case OBS_COMBO_FORMAT_INT:
			obs_data_set_int(option, "value", obs_property_list_item_int(prop, i));
			break;
		case OBS_COMBO_FORMAT_FLOAT:
			obs_data_set_double(option, "value", obs_property_list_item_float(prop, i));
			break;
		case OBS_COMBO_FORMAT_BOOL:
			obs_data_set_bool(option, "value", obs_property_list_item_bool(prop, i));
			break;
		default: {
			const char *value = obs_property_list_item_string(prop, i);
			obs_data_set_string(option, "value", value ? value : "");
			break;
		}
		}
		obs_data_array_push_back(options, option);
	}
	obs_data_set_array(item, "options", options);
}

void describeProperties(obs_properties_t *props, obs_data_array_t *out)
{
	for (obs_property_t *prop = obs_properties_first(props); prop; obs_property_next(&prop)) {
		const enum obs_property_type type = obs_property_get_type(prop);

		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "name", obs_property_name(prop));
		obs_data_set_string(item, "type", propertyTypeName(type));
		const char *description = obs_property_description(prop);
		obs_data_set_string(item, "label", description ? description : "");
		const char *longDescription = obs_property_long_description(prop);
		if (longDescription && *longDescription)
			obs_data_set_string(item, "help", longDescription);
		obs_data_set_bool(item, "visible", obs_property_visible(prop));
		obs_data_set_bool(item, "enabled", obs_property_enabled(prop));

		switch (type) {
		case OBS_PROPERTY_INT:
			obs_data_set_int(item, "min", obs_property_int_min(prop));
			obs_data_set_int(item, "max", obs_property_int_max(prop));
			obs_data_set_int(item, "step", obs_property_int_step(prop));
			obs_data_set_string(item, "suffix", obs_property_int_suffix(prop));
			break;
		case OBS_PROPERTY_FLOAT:
			obs_data_set_double(item, "min", obs_property_float_min(prop));
			obs_data_set_double(item, "max", obs_property_float_max(prop));
			obs_data_set_double(item, "step", obs_property_float_step(prop));
			obs_data_set_string(item, "suffix", obs_property_float_suffix(prop));
			break;
		case OBS_PROPERTY_TEXT: {
			const enum obs_text_type textType = obs_property_text_type(prop);
			obs_data_set_string(item, "textType",
					    textType == OBS_TEXT_PASSWORD
						    ? "password"
						    : (textType == OBS_TEXT_MULTILINE
							       ? "multiline"
							       : (textType == OBS_TEXT_INFO ? "info" : "default")));
			break;
		}
		case OBS_PROPERTY_PATH: {
			const enum obs_path_type pathType = obs_property_path_type(prop);
			obs_data_set_string(item, "pathType",
					    pathType == OBS_PATH_DIRECTORY
						    ? "directory"
						    : (pathType == OBS_PATH_FILE_SAVE ? "file_save" : "file"));
			const char *filter = obs_property_path_filter(prop);
			if (filter)
				obs_data_set_string(item, "filter", filter);
			break;
		}
		case OBS_PROPERTY_LIST:
			describeList(prop, item);
			break;
		case OBS_PROPERTY_EDITABLE_LIST: {
			const char *filter = obs_property_editable_list_filter(prop);
			if (filter)
				obs_data_set_string(item, "filter", filter);
			break;
		}
		case OBS_PROPERTY_GROUP: {
			OBSDataArrayAutoRelease children = obs_data_array_create();
			obs_properties_t *content = obs_property_group_content(prop);
			if (content)
				describeProperties(content, children);
			obs_data_set_array(item, "properties", children);
			obs_data_set_bool(item, "checkable", obs_property_group_type(prop) == OBS_GROUP_CHECKABLE);
			break;
		}
		default:
			break;
		}

		obs_data_array_push_back(out, item);
	}
}

// obs-websocket ne sérialise que les valeurs explicites : on convertit donc les défauts en valeurs explicites.
void writeDefaults(obs_data_t *res, obs_data_t *defaults)
{
	if (!defaults)
		return;
	OBSDataAutoRelease flat = obs_data_create_from_json(obs_data_get_json_with_defaults(defaults));
	obs_data_set_obj(res, "defaults", flat);
}

void writeProperties(obs_properties_t *props, obs_data_t *res)
{
	OBSDataArrayAutoRelease array = obs_data_array_create();
	if (props)
		describeProperties(props, array);
	obs_data_set_array(res, "properties", array);
}

} // namespace

void handleSourceKinds(obs_data_t *, obs_data_t *res)
{
	const auto append = [](obs_data_array_t *array, const char *id) {
		const uint32_t flags = obs_get_source_output_flags(id);
		if (flags & OBS_SOURCE_CAP_DISABLED)
			return;

		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "kind", id);
		const char *displayName = obs_source_get_display_name(id);
		obs_data_set_string(item, "displayName", displayName ? displayName : id);
		obs_data_set_bool(item, "video", (flags & OBS_SOURCE_VIDEO) != 0);
		obs_data_set_bool(item, "audio", (flags & OBS_SOURCE_AUDIO) != 0);
		obs_data_set_bool(item, "interactive", (flags & OBS_SOURCE_INTERACTION) != 0);
		obs_data_set_bool(item, "media", (flags & OBS_SOURCE_CONTROLLABLE_MEDIA) != 0);
		obs_data_set_bool(item, "deprecated", (flags & OBS_SOURCE_DEPRECATED) != 0);
		obs_data_array_push_back(array, item);
	};

	OBSDataArrayAutoRelease inputs = obs_data_array_create();
	OBSDataArrayAutoRelease filters = obs_data_array_create();
	OBSDataArrayAutoRelease transitions = obs_data_array_create();
	const char *id = nullptr;
	for (size_t i = 0; obs_enum_input_types(i, &id); i++)
		append(inputs, id);
	for (size_t i = 0; obs_enum_filter_types(i, &id); i++)
		append(filters, id);
	for (size_t i = 0; obs_enum_transition_types(i, &id); i++)
		append(transitions, id);

	obs_data_set_array(res, "inputs", inputs);
	obs_data_set_array(res, "filters", filters);
	obs_data_set_array(res, "transitions", transitions);
}

void handleProperties(obs_data_t *req, obs_data_t *res)
{
	ComScope com;

	std::string target = obs_data_get_string(req, "target");
	if (target.empty())
		target = "source";
	const std::string kind = obs_data_get_string(req, "kind");
	const std::string name = obs_data_get_string(req, "name");
	const std::string filterName = obs_data_get_string(req, "filter");

	if (target == "source" && !name.empty()) {
		OBSSourceAutoRelease parent = obs_get_source_by_name(name.c_str());
		if (!parent)
			throw Error("Source introuvable : " + name);

		OBSSourceAutoRelease filter;
		if (!filterName.empty()) {
			filter = obs_source_get_filter_by_name(parent, filterName.c_str());
			if (!filter)
				throw Error("Filtre introuvable : " + filterName);
		}
		obs_source_t *source = filterName.empty() ? parent.Get() : filter.Get();

		PropertiesHolder holder(obs_source_properties(source));
		OBSDataAutoRelease settings = obs_source_get_settings(source);
		if (holder.props)
			obs_properties_apply_settings(holder.props, settings);
		writeProperties(holder.props, res);
		obs_data_set_string(res, "kind", obs_source_get_id(source));
		obs_data_set_obj(res, "settings", settings);

		OBSDataAutoRelease defaults = obs_get_source_defaults(obs_source_get_id(source));
		writeDefaults(res, defaults);
		return;
	}

	if (kind.empty())
		throw Error("Indique « kind » (type) ou « name » (source existante).");

	if (target == "source") {
		PropertiesHolder holder(obs_get_source_properties(kind.c_str()));
		if (!holder.props)
			throw Error("Type de source inconnu ou sans propriétés : " + kind);
		writeProperties(holder.props, res);
		OBSDataAutoRelease defaults = obs_get_source_defaults(kind.c_str());
		writeDefaults(res, defaults);
	} else if (target == "encoder") {
		PropertiesHolder holder(obs_get_encoder_properties(kind.c_str()));
		if (!holder.props)
			throw Error("Encodeur inconnu : " + kind);
		writeProperties(holder.props, res);
		OBSDataAutoRelease defaults = obs_encoder_defaults(kind.c_str());
		writeDefaults(res, defaults);
	} else if (target == "service") {
		PropertiesHolder holder(obs_get_service_properties(kind.c_str()));
		if (!holder.props)
			throw Error("Service inconnu : " + kind);
		writeProperties(holder.props, res);
		OBSDataAutoRelease defaults = obs_service_defaults(kind.c_str());
		writeDefaults(res, defaults);
	} else if (target == "output") {
		PropertiesHolder holder(obs_get_output_properties(kind.c_str()));
		if (!holder.props)
			throw Error("Sortie inconnue : " + kind);
		writeProperties(holder.props, res);
		OBSDataAutoRelease defaults = obs_output_defaults(kind.c_str());
		writeDefaults(res, defaults);
	} else {
		throw Error("target doit valoir source, encoder, service ou output.");
	}
}

void handleEncoders(obs_data_t *, obs_data_t *res)
{
	OBSDataArrayAutoRelease video = obs_data_array_create();
	OBSDataArrayAutoRelease audio = obs_data_array_create();

	const char *id = nullptr;
	for (size_t i = 0; obs_enum_encoder_types(i, &id); i++) {
		const uint32_t caps = obs_get_encoder_caps(id);
		if (caps & OBS_ENCODER_CAP_INTERNAL)
			continue;

		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "id", id);
		const char *displayName = obs_encoder_get_display_name(id);
		obs_data_set_string(item, "displayName", displayName ? displayName : id);
		const char *codec = obs_get_encoder_codec(id);
		obs_data_set_string(item, "codec", codec ? codec : "");
		obs_data_set_bool(item, "deprecated", (caps & OBS_ENCODER_CAP_DEPRECATED) != 0);
		obs_data_set_bool(item, "hardwareTexture", (caps & OBS_ENCODER_CAP_PASS_TEXTURE) != 0);
		obs_data_array_push_back(obs_get_encoder_type(id) == OBS_ENCODER_VIDEO ? video.Get() : audio.Get(),
					 item);
	}
	obs_data_set_array(res, "video", video);
	obs_data_set_array(res, "audio", audio);
}

void handleServices(obs_data_t *, obs_data_t *res)
{
	OBSDataArrayAutoRelease array = obs_data_array_create();
	const char *id = nullptr;
	for (size_t i = 0; obs_enum_service_types(i, &id); i++) {
		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "id", id);
		const char *displayName = obs_service_get_display_name(id);
		obs_data_set_string(item, "displayName", displayName ? displayName : id);
		obs_data_array_push_back(array, item);
	}
	obs_data_set_array(res, "services", array);
}

void handleOutputs(obs_data_t *, obs_data_t *res)
{
	OBSDataArrayAutoRelease array = obs_data_array_create();
	const char *id = nullptr;
	for (size_t i = 0; obs_enum_output_types(i, &id); i++) {
		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "id", id);
		const char *displayName = obs_output_get_display_name(id);
		obs_data_set_string(item, "displayName", displayName ? displayName : id);
		obs_data_array_push_back(array, item);
	}
	obs_data_set_array(res, "outputs", array);
}

void handleModules(obs_data_t *, obs_data_t *res)
{
	OBSDataArrayAutoRelease array = obs_data_array_create();
	obs_enum_modules(
		[](void *param, obs_module_t *module) {
			auto *list = static_cast<obs_data_array_t *>(param);
			OBSDataAutoRelease item = obs_data_create();
			const char *file = obs_get_module_file_name(module);
			const char *name = obs_get_module_name(module);
			const char *author = obs_get_module_author(module);
			const char *description = obs_get_module_description(module);
			obs_data_set_string(item, "file", file ? file : "");
			obs_data_set_string(item, "name", name ? name : "");
			obs_data_set_string(item, "author", author ? author : "");
			obs_data_set_string(item, "description", description ? description : "");
			obs_data_array_push_back(list, item);
		},
		array.Get());
	obs_data_set_array(res, "modules", array);
}

} // namespace oc::introspect
