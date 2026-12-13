// OBSControl : actions que le protocole obs-websocket ne propose pas.
#include "plugin.hpp"

#include <util/platform.h>

#include <algorithm>
#include <string>
#include <vector>

namespace oc::actions {
namespace {

// Résout un élément de scène. `sceneSource` garde la scène vivante pendant l'utilisation de l'élément.
obs_sceneitem_t *findItem(obs_data_t *req, OBSSourceAutoRelease &sceneSource)
{
	const std::string sceneName = requireString(req, "scene");
	sceneSource = obs_get_source_by_name(sceneName.c_str());
	if (!sceneSource)
		throw Error("Scène introuvable : " + sceneName);

	obs_scene_t *scene = obs_scene_from_source(sceneSource);
	if (!scene)
		scene = obs_group_from_source(sceneSource);
	if (!scene)
		throw Error("« " + sceneName + " » n'est ni une scène ni un groupe.");

	const long long itemId = obs_data_get_int(req, "sceneItemId");
	obs_sceneitem_t *item = obs_scene_find_sceneitem_by_id(scene, itemId);
	if (!item)
		throw Error("Élément de scène introuvable : " + std::to_string(itemId));
	return item;
}

enum obs_scale_type parseScaleFilter(const std::string &value)
{
	if (value == "disable")
		return OBS_SCALE_DISABLE;
	if (value == "point")
		return OBS_SCALE_POINT;
	if (value == "bilinear")
		return OBS_SCALE_BILINEAR;
	if (value == "bicubic")
		return OBS_SCALE_BICUBIC;
	if (value == "lanczos")
		return OBS_SCALE_LANCZOS;
	if (value == "area")
		return OBS_SCALE_AREA;
	throw Error("scaleFilter doit valoir disable, point, bilinear, bicubic, lanczos ou area.");
}

const char *scaleFilterName(enum obs_scale_type value)
{
	switch (value) {
	case OBS_SCALE_POINT:
		return "point";
	case OBS_SCALE_BILINEAR:
		return "bilinear";
	case OBS_SCALE_BICUBIC:
		return "bicubic";
	case OBS_SCALE_LANCZOS:
		return "lanczos";
	case OBS_SCALE_AREA:
		return "area";
	default:
		return "disable";
	}
}

// Applique une transition d'apparition (show=true) ou de disparition (show=false).
void applyItemTransition(obs_sceneitem_t *item, bool show, obs_data_t *config)
{
	const std::string kind = obs_data_get_string(config, "kind");
	if (kind.empty()) {
		obs_sceneitem_set_transition(item, show, nullptr);
		return;
	}

	OBSDataAutoRelease settings = obs_data_get_obj(config, "settings");
	OBSSourceAutoRelease transition =
		obs_source_create_private(kind.c_str(), show ? "show-transition" : "hide-transition", settings);
	if (!transition)
		throw Error("Transition inconnue : " + kind);
	obs_sceneitem_set_transition(item, show, transition);

	if (obs_data_has_user_value(config, "durationMs"))
		obs_sceneitem_set_transition_duration(item, show,
						      static_cast<uint32_t>(obs_data_get_int(config, "durationMs")));
}

enum obs_deinterlace_mode parseDeinterlaceMode(const std::string &value)
{
	if (value == "disable")
		return OBS_DEINTERLACE_MODE_DISABLE;
	if (value == "discard")
		return OBS_DEINTERLACE_MODE_DISCARD;
	if (value == "retro")
		return OBS_DEINTERLACE_MODE_RETRO;
	if (value == "blend")
		return OBS_DEINTERLACE_MODE_BLEND;
	if (value == "blend_2x")
		return OBS_DEINTERLACE_MODE_BLEND_2X;
	if (value == "linear")
		return OBS_DEINTERLACE_MODE_LINEAR;
	if (value == "linear_2x")
		return OBS_DEINTERLACE_MODE_LINEAR_2X;
	if (value == "yadif")
		return OBS_DEINTERLACE_MODE_YADIF;
	if (value == "yadif_2x")
		return OBS_DEINTERLACE_MODE_YADIF_2X;
	throw Error("Mode de désentrelacement inconnu : " + value);
}

// Découpe une chaîne UTF-8 en caractères, pour les envoyer un par un à une source interactive.
std::vector<std::string> splitUtf8(const std::string &text)
{
	std::vector<std::string> characters;
	for (size_t i = 0; i < text.size();) {
		const unsigned char lead = static_cast<unsigned char>(text[i]);
		size_t length = 1;
		if ((lead & 0xE0) == 0xC0)
			length = 2;
		else if ((lead & 0xF0) == 0xE0)
			length = 3;
		else if ((lead & 0xF8) == 0xF0)
			length = 4;
		characters.push_back(text.substr(i, length));
		i += length;
	}
	return characters;
}

std::string takeBfreeString(char *value)
{
	std::string result = value ? value : "";
	bfree(value);
	return result;
}

} // namespace

void handleCreateGroup(obs_data_t *req, obs_data_t *res)
{
	const std::string sceneName = requireString(req, "scene");
	const std::string groupName = requireString(req, "name");

	OBSSourceAutoRelease sceneSource = obs_get_source_by_name(sceneName.c_str());
	obs_scene_t *scene = sceneSource ? obs_scene_from_source(sceneSource) : nullptr;
	if (!scene)
		throw Error("Scène introuvable : " + sceneName);

	OBSSourceAutoRelease existing = obs_get_source_by_name(groupName.c_str());
	if (existing)
		throw Error("Le nom « " + groupName + " » est déjà utilisé.");

	obs_sceneitem_t *group = obs_scene_add_group2(scene, groupName.c_str(), true);
	if (!group)
		throw Error("Impossible de créer le groupe « " + groupName + " ».");

	OBSDataArrayAutoRelease items = obs_data_get_array(req, "sceneItemIds");
	const size_t count = items ? obs_data_array_count(items) : 0;
	for (size_t i = 0; i < count; i++) {
		OBSDataAutoRelease entry = obs_data_array_item(items, i);
		obs_sceneitem_t *item = obs_scene_find_sceneitem_by_id(scene, obs_data_get_int(entry, "id"));
		if (item)
			obs_sceneitem_group_add_item(group, item);
	}
	obs_data_set_int(res, "sceneItemId", obs_sceneitem_get_id(group));
}

void handleUngroup(obs_data_t *req, obs_data_t *)
{
	OBSSourceAutoRelease sceneSource;
	obs_sceneitem_t *item = findItem(req, sceneSource);
	if (!obs_sceneitem_is_group(item))
		throw Error("Cet élément n'est pas un groupe.");
	obs_sceneitem_group_ungroup2(item, true);
}

void handleSetItemAdvanced(obs_data_t *req, obs_data_t *res)
{
	OBSSourceAutoRelease sceneSource;
	obs_sceneitem_t *item = findItem(req, sceneSource);

	if (obs_data_has_user_value(req, "scaleFilter"))
		obs_sceneitem_set_scale_filter(item, parseScaleFilter(obs_data_get_string(req, "scaleFilter")));

	if (obs_data_has_user_value(req, "showTransition")) {
		OBSDataAutoRelease config = obs_data_get_obj(req, "showTransition");
		applyItemTransition(item, true, config);
	}
	if (obs_data_has_user_value(req, "hideTransition")) {
		OBSDataAutoRelease config = obs_data_get_obj(req, "hideTransition");
		applyItemTransition(item, false, config);
	}

	obs_data_set_string(res, "scaleFilter", scaleFilterName(obs_sceneitem_get_scale_filter(item)));
	obs_data_set_int(res, "showTransitionDurationMs", obs_sceneitem_get_transition_duration(item, true));
	obs_data_set_int(res, "hideTransitionDurationMs", obs_sceneitem_get_transition_duration(item, false));
}

void handleSourceInteract(obs_data_t *req, obs_data_t *)
{
	const std::string sourceName = requireString(req, "source");
	const std::string type = requireString(req, "type");

	OBSSourceAutoRelease source = obs_get_source_by_name(sourceName.c_str());
	if (!source)
		throw Error("Source introuvable : " + sourceName);
	if (!(obs_source_get_output_flags(source) & OBS_SOURCE_INTERACTION))
		throw Error("La source « " + sourceName + " » n'est pas interactive.");

	struct obs_mouse_event mouse = {};
	mouse.x = static_cast<int32_t>(obs_data_get_int(req, "x"));
	mouse.y = static_cast<int32_t>(obs_data_get_int(req, "y"));
	mouse.modifiers = static_cast<uint32_t>(obs_data_get_int(req, "modifiers"));

	if (type == "mouse_move") {
		obs_source_send_mouse_move(source, &mouse, false);
	} else if (type == "mouse_click") {
		const std::string button = obs_data_get_string(req, "button");
		int32_t buttonType = MOUSE_LEFT;
		if (button == "middle")
			buttonType = MOUSE_MIDDLE;
		else if (button == "right")
			buttonType = MOUSE_RIGHT;
		const int count = std::max(1, static_cast<int>(obs_data_get_int(req, "clickCount")));
		obs_source_send_mouse_move(source, &mouse, false);
		obs_source_send_mouse_click(source, &mouse, buttonType, false, static_cast<uint32_t>(count));
		obs_source_send_mouse_click(source, &mouse, buttonType, true, static_cast<uint32_t>(count));
	} else if (type == "mouse_wheel") {
		obs_source_send_mouse_wheel(source, &mouse, static_cast<int>(obs_data_get_int(req, "deltaX")),
					    static_cast<int>(obs_data_get_int(req, "deltaY")));
	} else if (type == "focus") {
		obs_source_send_focus(source, !obs_data_has_user_value(req, "focus") || obs_data_get_bool(req, "focus"));
	} else if (type == "key") {
		for (const std::string &character : splitUtf8(obs_data_get_string(req, "text"))) {
			std::string buffer = character;
			struct obs_key_event key = {};
			key.modifiers = static_cast<uint32_t>(obs_data_get_int(req, "modifiers"));
			key.text = buffer.data();
			key.native_vkey = static_cast<uint32_t>(obs_data_get_int(req, "nativeVkey"));
			obs_source_send_key_click(source, &key, false);
			obs_source_send_key_click(source, &key, true);
		}
	} else {
		throw Error("type doit valoir mouse_move, mouse_click, mouse_wheel, focus ou key.");
	}
}

void handleSetDeinterlace(obs_data_t *req, obs_data_t *)
{
	const std::string sourceName = requireString(req, "source");
	OBSSourceAutoRelease source = obs_get_source_by_name(sourceName.c_str());
	if (!source)
		throw Error("Source introuvable : " + sourceName);

	obs_source_set_deinterlace_mode(source, parseDeinterlaceMode(requireString(req, "mode")));
	if (obs_data_has_user_value(req, "fieldOrder")) {
		const std::string order = obs_data_get_string(req, "fieldOrder");
		obs_source_set_deinterlace_field_order(source, order == "bottom" ? OBS_DEINTERLACE_FIELD_ORDER_BOTTOM
										 : OBS_DEINTERLACE_FIELD_ORDER_TOP);
	}
}

void handleFrontendAction(obs_data_t *req, obs_data_t *res)
{
	const std::string action = requireString(req, "action");

	const auto requireSource = [req]() {
		const std::string name = requireString(req, "source");
		obs_source_t *source = obs_get_source_by_name(name.c_str());
		if (!source)
			throw Error("Source introuvable : " + name);
		return OBSSourceAutoRelease(source);
	};

	if (action == "save") {
		obs_frontend_save();
	} else if (action == "open_properties") {
		OBSSourceAutoRelease source = requireSource();
		obs_frontend_open_source_properties(source);
	} else if (action == "open_filters") {
		OBSSourceAutoRelease source = requireSource();
		obs_frontend_open_source_filters(source);
	} else if (action == "open_interaction") {
		OBSSourceAutoRelease source = requireSource();
		obs_frontend_open_source_interaction(source);
	} else if (action == "take_screenshot") {
		const char *name = obs_data_get_string(req, "source");
		if (name && *name) {
			OBSSourceAutoRelease source = requireSource();
			obs_frontend_take_source_screenshot(source);
		} else {
			obs_frontend_take_screenshot();
		}
	} else if (action == "get_last_paths") {
		obs_data_set_string(res, "recording", takeBfreeString(obs_frontend_get_last_recording()).c_str());
		obs_data_set_string(res, "replay", takeBfreeString(obs_frontend_get_last_replay()).c_str());
		obs_data_set_string(res, "screenshot", takeBfreeString(obs_frontend_get_last_screenshot()).c_str());
		obs_data_set_string(res, "recordingDirectory",
				    takeBfreeString(obs_frontend_get_current_record_output_path()).c_str());
	} else if (action == "set_preview_enabled") {
		obs_frontend_set_preview_enabled(obs_data_get_bool(req, "enabled"));
	} else if (action == "get_preview_enabled") {
		obs_data_set_bool(res, "enabled", obs_frontend_preview_enabled());
	} else {
		throw Error("Action inconnue : " + action);
	}
}

void handleTailLog(obs_data_t *req, obs_data_t *res)
{
	long long wanted = obs_data_get_int(req, "lines");
	if (wanted <= 0)
		wanted = 100;
	wanted = std::min<long long>(wanted, 2000);

	// La configuration d'OBS est deux niveaux au-dessus de plugin_config/obs-control/.
	char *moduleConfig = obs_module_config_path("");
	if (!moduleConfig)
		throw Error("Dossier de configuration d'OBS introuvable.");
	std::string logDirectory = moduleConfig;
	bfree(moduleConfig);
	std::replace(logDirectory.begin(), logDirectory.end(), '\\', '/');
	while (!logDirectory.empty() && logDirectory.back() == '/')
		logDirectory.pop_back();
	for (int level = 0; level < 2; level++) {
		const size_t slash = logDirectory.find_last_of('/');
		if (slash == std::string::npos)
			throw Error("Dossier de configuration d'OBS introuvable.");
		logDirectory.resize(slash);
	}
	logDirectory += "/logs";

	// Les journaux sont nommés par date : le plus récent est le dernier par ordre alphabétique.
	std::string newest;
	os_dir_t *directory = os_opendir(logDirectory.c_str());
	if (!directory)
		throw Error("Dossier des journaux introuvable.");
	while (struct os_dirent *entry = os_readdir(directory)) {
		if (!entry->directory && std::string(entry->d_name) > newest)
			newest = entry->d_name;
	}
	os_closedir(directory);
	if (newest.empty())
		throw Error("Aucun journal trouvé.");

	const std::string path = logDirectory + "/" + newest;
	char *content = os_quick_read_utf8_file(path.c_str());
	if (!content)
		throw Error("Impossible de lire le journal " + path);
	const std::string text = content;
	bfree(content);

	size_t position = text.size();
	long long remaining = wanted;
	while (position > 0 && remaining > 0) {
		const size_t newline = text.rfind('\n', position - 1);
		if (newline == std::string::npos) {
			position = 0;
			break;
		}
		position = newline;
		remaining--;
	}
	obs_data_set_string(res, "file", path.c_str());
	obs_data_set_string(res, "text", text.substr(position > 0 ? position + 1 : 0).c_str());
}

} // namespace oc::actions
