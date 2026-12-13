// OBSControl : multistream natif.
//
// Chaque destination est une sortie RTMP(S) supplémentaire créée dans OBS.
// - mode "shared" : réutilise les encodeurs du stream principal (aucun coût d'encodage en plus) ;
// - mode "dedicated" : possède ses propres encodeurs (autre débit ou autre résolution).
//
// Verrouillage :
// - Destination::opMutex sérialise start/stop d'une destination (jamais pris par les signaux) ;
// - g_mutex protège la liste et les champs (pris brièvement, y compris depuis les signaux).
// Pour éviter tout interblocage, on n'appelle jamais obs_output_start/stop en tenant g_mutex.
#include "plugin.hpp"

#include <util/platform.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <memory>
#include <mutex>
#include <random>
#include <vector>

namespace oc::multistream {
namespace {

enum class State { Offline, Starting, Live, Reconnecting, Stopping, Error };

const char *stateName(State state)
{
	switch (state) {
	case State::Offline:
		return "offline";
	case State::Starting:
		return "starting";
	case State::Live:
		return "live";
	case State::Reconnecting:
		return "reconnecting";
	case State::Stopping:
		return "stopping";
	case State::Error:
		return "error";
	}
	return "offline";
}

struct Destination {
	std::string id;
	std::string name;
	std::string platform = "custom";
	std::string server;
	std::string keyProtected;
	bool enabled = true; // démarre et s'arrête avec le stream principal

	std::string encoderMode = "shared";
	std::string videoEncoder;
	std::string preset;
	std::string profile;
	std::string encoderSettingsJson; // réglages bruts supplémentaires
	int videoBitrate = 6000;
	int keyintSec = 2;
	int audioBitrate = 160;
	int audioTrack = 0;
	int width = 0;
	int height = 0;

	// Exécution
	std::mutex opMutex;
	obs_output_t *output = nullptr;
	obs_service_t *service = nullptr;
	obs_encoder_t *ownedVideo = nullptr;
	obs_encoder_t *ownedAudio = nullptr;

	State state = State::Offline;
	std::string lastError;
	long long lastErrorCode = 0;
	std::string warning;

	uint64_t liveSinceNs = 0;
	uint64_t sampleBytes = 0;
	uint64_t sampleNs = 0;
	double kbps = 0.0;
};

using DestinationPtr = std::shared_ptr<Destination>;

std::mutex g_mutex;
std::vector<DestinationPtr> g_destinations;
std::string g_configPath;
std::atomic<bool> g_shuttingDown{false};

// Échantillon de débit du stream principal.
uint64_t g_mainSampleBytes = 0;
uint64_t g_mainSampleNs = 0;
double g_mainKbps = 0.0;

std::string newId()
{
	static std::mutex rngMutex;
	static std::mt19937_64 rng{std::random_device{}()};
	std::lock_guard<std::mutex> lock(rngMutex);

	static const char *hex = "0123456789abcdef";
	uint64_t value = rng();
	std::string id(12, '0');
	for (char &c : id) {
		c = hex[value & 0xF];
		value >>= 4;
	}
	return id;
}

const char *stopCodeMessage(long long code)
{
	switch (code) {
	case OBS_OUTPUT_BAD_PATH:
		return "URL du serveur invalide.";
	case OBS_OUTPUT_CONNECT_FAILED:
		return "Connexion au serveur impossible (réseau, pare-feu ou mauvaise URL).";
	case OBS_OUTPUT_INVALID_STREAM:
		return "La plateforme a refusé la clé de stream.";
	case OBS_OUTPUT_DISCONNECTED:
		return "Connexion perdue avec le serveur.";
	case OBS_OUTPUT_UNSUPPORTED:
		return "Format ou codec non pris en charge par la sortie.";
	case OBS_OUTPUT_NO_SPACE:
		return "Espace disque insuffisant.";
	case OBS_OUTPUT_ENCODE_ERROR:
		return "Erreur de l'encodeur.";
	default:
		return "Erreur de sortie inconnue.";
	}
}

// --- Persistance ----------------------------------------------------------

void saveLocked()
{
	if (g_configPath.empty())
		return;

	OBSDataArrayAutoRelease array = obs_data_array_create();
	for (const DestinationPtr &d : g_destinations) {
		OBSDataAutoRelease item = obs_data_create();
		obs_data_set_string(item, "id", d->id.c_str());
		obs_data_set_string(item, "name", d->name.c_str());
		obs_data_set_string(item, "platform", d->platform.c_str());
		obs_data_set_string(item, "server", d->server.c_str());
		obs_data_set_string(item, "keyProtected", d->keyProtected.c_str());
		obs_data_set_bool(item, "enabled", d->enabled);
		obs_data_set_string(item, "encoderMode", d->encoderMode.c_str());
		obs_data_set_string(item, "videoEncoder", d->videoEncoder.c_str());
		obs_data_set_string(item, "preset", d->preset.c_str());
		obs_data_set_string(item, "profile", d->profile.c_str());
		obs_data_set_string(item, "encoderSettingsJson", d->encoderSettingsJson.c_str());
		obs_data_set_int(item, "videoBitrate", d->videoBitrate);
		obs_data_set_int(item, "keyintSec", d->keyintSec);
		obs_data_set_int(item, "audioBitrate", d->audioBitrate);
		obs_data_set_int(item, "audioTrack", d->audioTrack);
		obs_data_set_int(item, "width", d->width);
		obs_data_set_int(item, "height", d->height);
		obs_data_array_push_back(array, item);
	}

	OBSDataAutoRelease root = obs_data_create();
	obs_data_set_int(root, "version", 1);
	obs_data_set_array(root, "destinations", array);
	if (!obs_data_save_json_pretty_safe(root, g_configPath.c_str(), ".tmp", ".bak"))
		oc_log(LOG_WARNING, "échec de l'enregistrement de la configuration multistream");
}

// Applique les champs présents dans `src`. Les champs absents ne changent pas.
void applyConfig(Destination &d, obs_data_t *src)
{
	const auto has = [src](const char *key) { return obs_data_has_user_value(src, key); };

	if (has("name"))
		d.name = obs_data_get_string(src, "name");
	if (has("platform"))
		d.platform = obs_data_get_string(src, "platform");
	if (has("server"))
		d.server = obs_data_get_string(src, "server");
	if (has("enabled"))
		d.enabled = obs_data_get_bool(src, "enabled");
	if (has("encoderMode"))
		d.encoderMode = obs_data_get_string(src, "encoderMode");
	if (has("videoEncoder"))
		d.videoEncoder = obs_data_get_string(src, "videoEncoder");
	if (has("preset"))
		d.preset = obs_data_get_string(src, "preset");
	if (has("profile"))
		d.profile = obs_data_get_string(src, "profile");
	if (has("videoBitrate"))
		d.videoBitrate = static_cast<int>(obs_data_get_int(src, "videoBitrate"));
	if (has("keyintSec"))
		d.keyintSec = static_cast<int>(obs_data_get_int(src, "keyintSec"));
	if (has("audioBitrate"))
		d.audioBitrate = static_cast<int>(obs_data_get_int(src, "audioBitrate"));
	if (has("audioTrack"))
		d.audioTrack = static_cast<int>(obs_data_get_int(src, "audioTrack"));
	if (has("width"))
		d.width = static_cast<int>(obs_data_get_int(src, "width"));
	if (has("height"))
		d.height = static_cast<int>(obs_data_get_int(src, "height"));
	if (has("encoderSettings")) {
		OBSDataAutoRelease extra = obs_data_get_obj(src, "encoderSettings");
		d.encoderSettingsJson = extra ? obs_data_get_json(extra) : "";
	}
}

void validate(const Destination &d)
{
	if (d.name.empty())
		throw Error("Le nom de la destination est obligatoire.");
	if (d.server.rfind("rtmp://", 0) != 0 && d.server.rfind("rtmps://", 0) != 0)
		throw Error("Le serveur doit commencer par rtmp:// ou rtmps://.");
	if (d.encoderMode != "shared" && d.encoderMode != "dedicated")
		throw Error("encoderMode doit valoir « shared » ou « dedicated ».");
	if (d.videoBitrate < 100 || d.videoBitrate > 200000)
		throw Error("videoBitrate doit être compris entre 100 et 200000 kb/s.");
	if (d.keyintSec < 1 || d.keyintSec > 20)
		throw Error("keyintSec doit être compris entre 1 et 20 secondes.");
	if (d.audioBitrate < 32 || d.audioBitrate > 512)
		throw Error("audioBitrate doit être compris entre 32 et 512 kb/s.");
	if (d.audioTrack < 0 || d.audioTrack >= MAX_AUDIO_MIXES)
		throw Error("audioTrack doit être compris entre 0 et 5.");
	if (d.width < 0 || d.height < 0 || (d.width > 0) != (d.height > 0))
		throw Error("width et height doivent être renseignés ensemble.");
}

// --- État et événements ---------------------------------------------------

void emitState(const std::string &id, const std::string &name, State state, const std::string &error)
{
	OBSDataAutoRelease data = obs_data_create();
	obs_data_set_string(data, "id", id.c_str());
	obs_data_set_string(data, "name", name.c_str());
	obs_data_set_string(data, "state", stateName(state));
	obs_data_set_string(data, "error", error.c_str());
	vendor::emit("destination_state_changed", data);
}

void emitListChanged()
{
	OBSDataAutoRelease data = obs_data_create();
	vendor::emit("destinations_changed", data);
}

void setState(Destination *d, State state, long long code = 0, const std::string &error = "")
{
	std::string id, name;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		const State previous = d->state;
		d->state = state;
		if (state == State::Live) {
			if (d->liveSinceNs == 0)
				d->liveSinceNs = os_gettime_ns();
			d->lastError.clear();
			d->lastErrorCode = 0;
		} else if (state == State::Offline || state == State::Error) {
			d->liveSinceNs = 0;
		}
		// Le compteur d'octets repart de zéro après une reconnexion : la mesure de débit aussi.
		if (state != State::Live || previous != state) {
			d->kbps = 0.0;
			d->sampleBytes = 0;
			d->sampleNs = 0;
		}
		if (state == State::Error) {
			d->lastError = error;
			d->lastErrorCode = code;
		}
		id = d->id;
		name = d->name;
	}
	emitState(id, name, state, error);
}

// --- Signaux de sortie (threads d'OBS) ------------------------------------

void onStarting(void *param, calldata_t *)
{
	setState(static_cast<Destination *>(param), State::Starting);
}

void onStart(void *param, calldata_t *)
{
	auto *d = static_cast<Destination *>(param);
	setState(d, State::Live);
	oc_log(LOG_INFO, "destination « %s » en direct", d->name.c_str());
}

void onStopping(void *param, calldata_t *)
{
	setState(static_cast<Destination *>(param), State::Stopping);
}

void onStop(void *param, calldata_t *data)
{
	auto *d = static_cast<Destination *>(param);
	const long long code = calldata_int(data, "code");
	if (code == OBS_OUTPUT_SUCCESS) {
		setState(d, State::Offline);
		oc_log(LOG_INFO, "destination « %s » arrêtée", d->name.c_str());
		return;
	}

	std::string message = stopCodeMessage(code);
	const char *detail = calldata_string(data, "last_error");
	if (detail && *detail)
		message += std::string(" (") + detail + ")";
	setState(d, State::Error, code, message);
	oc_log(LOG_WARNING, "destination « %s » en erreur, code %lld", d->name.c_str(), code);
}

void onReconnect(void *param, calldata_t *)
{
	setState(static_cast<Destination *>(param), State::Reconnecting);
}

void onReconnectSuccess(void *param, calldata_t *)
{
	setState(static_cast<Destination *>(param), State::Live);
}

const struct {
	const char *name;
	signal_callback_t callback;
} kSignals[] = {
	{"starting", onStarting},       {"start", onStart},         {"stopping", onStopping},
	{"stop", onStop},               {"reconnect", onReconnect}, {"reconnect_success", onReconnectSuccess},
};

// --- Cycle de vie ---------------------------------------------------------

// Appeler avec opMutex tenu et la sortie inactive (bloque le temps que le thread de sortie se termine).
void teardownRuntime(Destination &d)
{
	obs_output_t *output;
	obs_service_t *service;
	obs_encoder_t *ownedVideo;
	obs_encoder_t *ownedAudio;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		output = d.output;
		service = d.service;
		ownedVideo = d.ownedVideo;
		ownedAudio = d.ownedAudio;
		d.output = nullptr;
		d.service = nullptr;
		d.ownedVideo = nullptr;
		d.ownedAudio = nullptr;
	}

	if (output) {
		signal_handler_t *handler = obs_output_get_signal_handler(output);
		for (const auto &signal : kSignals)
			signal_handler_disconnect(handler, signal.name, signal.callback, &d);
		obs_output_release(output);
	}
	obs_service_release(service);
	obs_encoder_release(ownedVideo);
	obs_encoder_release(ownedAudio);
}

// Choisit, dans une liste de propriétés, la valeur correspondant à `wanted` sans tenir compte de la casse.
void setListValue(obs_properties_t *props, obs_data_t *settings, const char *key, const std::string &wanted)
{
	obs_property_t *prop = obs_properties_get(props, key);
	if (!prop || obs_property_get_type(prop) != OBS_PROPERTY_LIST)
		return;

	const size_t count = obs_property_list_item_count(prop);
	for (size_t i = 0; i < count; i++) {
		const char *value = obs_property_list_item_string(prop, i);
		if (value && _stricmp(value, wanted.c_str()) == 0) {
			obs_data_set_string(settings, key, value);
			return;
		}
	}
}

obs_encoder_t *createDedicatedVideoEncoder(const Destination &d, const std::string &encoderName)
{
	std::string id = d.videoEncoder;
	if (id.empty()) {
		// Par défaut : même encodeur que le stream principal s'il tourne, sinon x264.
		OBSOutputAutoRelease main = obs_frontend_get_streaming_output();
		obs_encoder_t *mainEncoder = main ? obs_output_get_video_encoder(main) : nullptr;
		id = mainEncoder ? obs_encoder_get_id(mainEncoder) : "obs_x264";
	}
	if (obs_get_encoder_type(id.c_str()) != OBS_ENCODER_VIDEO)
		throw Error("Encodeur vidéo inconnu : " + id);

	OBSDataAutoRelease settings = obs_encoder_defaults(id.c_str());
	if (!settings)
		settings = obs_data_create();

	obs_data_set_int(settings, "bitrate", d.videoBitrate);
	obs_data_set_int(settings, "keyint_sec", d.keyintSec);

	obs_properties_t *props = obs_get_encoder_properties(id.c_str());
	if (props) {
		setListValue(props, settings, "rate_control", "CBR");
		if (!d.profile.empty())
			setListValue(props, settings, "profile", d.profile);
		if (!d.preset.empty()) {
			// Selon l'encodeur, le préréglage s'appelle "preset" ou "preset2".
			setListValue(props, settings, "preset", d.preset);
			setListValue(props, settings, "preset2", d.preset);
		}
		obs_properties_destroy(props);
	}

	if (!d.encoderSettingsJson.empty()) {
		OBSDataAutoRelease extra = obs_data_create_from_json(d.encoderSettingsJson.c_str());
		if (extra)
			obs_data_apply(settings, extra);
	}

	obs_encoder_t *encoder = obs_video_encoder_create(id.c_str(), encoderName.c_str(), settings, nullptr);
	if (!encoder)
		throw Error("Impossible de créer l'encodeur vidéo " + id + ".");

	if (d.width > 0 && d.height > 0)
		obs_encoder_set_scaled_size(encoder, static_cast<uint32_t>(d.width), static_cast<uint32_t>(d.height));
	obs_encoder_set_video(encoder, obs_get_video());
	return encoder;
}

obs_encoder_t *createDedicatedAudioEncoder(const Destination &d, const std::string &encoderName)
{
	const char *id = obs_get_encoder_type("ffmpeg_aac") == OBS_ENCODER_AUDIO ? "ffmpeg_aac" : "CoreAudio_AAC";

	OBSDataAutoRelease settings = obs_data_create();
	obs_data_set_int(settings, "bitrate", d.audioBitrate);

	obs_encoder_t *encoder =
		obs_audio_encoder_create(id, encoderName.c_str(), settings, static_cast<size_t>(d.audioTrack), nullptr);
	if (!encoder)
		throw Error("Impossible de créer l'encodeur audio AAC.");
	obs_encoder_set_audio(encoder, obs_get_audio());
	return encoder;
}

void startDestination(const DestinationPtr &d)
{
	std::lock_guard<std::mutex> op(d->opMutex);

	Destination snapshot;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		if (d->output && (obs_output_active(d->output) || d->state == State::Starting))
			return; // déjà en cours

		snapshot.id = d->id;
		snapshot.name = d->name;
		snapshot.platform = d->platform;
		snapshot.server = d->server;
		snapshot.keyProtected = d->keyProtected;
		snapshot.encoderMode = d->encoderMode;
		snapshot.videoEncoder = d->videoEncoder;
		snapshot.preset = d->preset;
		snapshot.profile = d->profile;
		snapshot.encoderSettingsJson = d->encoderSettingsJson;
		snapshot.videoBitrate = d->videoBitrate;
		snapshot.keyintSec = d->keyintSec;
		snapshot.audioBitrate = d->audioBitrate;
		snapshot.audioTrack = d->audioTrack;
		snapshot.width = d->width;
		snapshot.height = d->height;
		d->warning.clear();
	}

	if (snapshot.keyProtected.empty())
		throw Error("Aucune clé de stream pour « " + snapshot.name + " » : renseigne-la dans l'application OBSControl.");

	teardownRuntime(*d);

	const std::string baseName = "obs-control-" + snapshot.id;
	obs_encoder_t *videoEncoder = nullptr;
	obs_encoder_t *audioEncoder = nullptr;
	obs_encoder_t *ownedVideo = nullptr;
	obs_encoder_t *ownedAudio = nullptr;

	if (snapshot.encoderMode == "shared") {
		OBSOutputAutoRelease main = obs_frontend_get_streaming_output();
		if (!main || !obs_output_active(main))
			throw Error("Le stream principal doit être lancé pour une destination en encodeur partagé.");
		videoEncoder = obs_output_get_video_encoder(main);
		audioEncoder = obs_output_get_audio_encoder(main, 0);
		if (!videoEncoder || !audioEncoder)
			throw Error("Encodeurs du stream principal introuvables.");
	} else {
		ownedVideo = createDedicatedVideoEncoder(snapshot, baseName + "-video");
		try {
			ownedAudio = createDedicatedAudioEncoder(snapshot, baseName + "-audio");
		} catch (...) {
			obs_encoder_release(ownedVideo);
			throw;
		}
		videoEncoder = ownedVideo;
		audioEncoder = ownedAudio;
	}

	std::string warning;
	const char *codec = obs_encoder_get_codec(videoEncoder);
	if (snapshot.platform == "twitch" && codec && std::strcmp(codec, "h264") != 0)
		warning = std::string("Twitch n'accepte en RTMP que le H.264, or l'encodeur produit du ") + codec + ".";

	OBSDataAutoRelease serviceSettings = obs_data_create();
	obs_data_set_string(serviceSettings, "server", snapshot.server.c_str());
	{
		std::string key = secure::unprotect(snapshot.keyProtected);
		obs_data_set_string(serviceSettings, "key", key.c_str());
		std::fill(key.begin(), key.end(), '\0');
	}
	obs_data_set_bool(serviceSettings, "use_auth", false);

	obs_service_t *service =
		obs_service_create_private("rtmp_custom", (baseName + "-service").c_str(), serviceSettings);
	obs_output_t *output = obs_output_create("rtmp_output", (baseName + "-output").c_str(), nullptr, nullptr);
	if (!service || !output) {
		obs_service_release(service);
		obs_output_release(output);
		obs_encoder_release(ownedVideo);
		obs_encoder_release(ownedAudio);
		throw Error("Impossible de créer la sortie RTMP (module obs-outputs absent ?).");
	}

	obs_output_set_video_encoder(output, videoEncoder);
	obs_output_set_audio_encoder(output, audioEncoder, 0);
	obs_output_set_service(output, service);
	obs_output_set_reconnect_settings(output, 25, 5);

	signal_handler_t *handler = obs_output_get_signal_handler(output);
	for (const auto &signal : kSignals)
		signal_handler_connect(handler, signal.name, signal.callback, d.get());

	{
		std::lock_guard<std::mutex> lock(g_mutex);
		d->output = output;
		d->service = service;
		d->ownedVideo = ownedVideo;
		d->ownedAudio = ownedAudio;
		d->warning = warning;
		d->state = State::Starting;
		d->lastError.clear();
		d->lastErrorCode = 0;
		d->sampleBytes = 0;
		d->sampleNs = 0;
		d->kbps = 0.0;
		d->liveSinceNs = 0;
	}
	emitState(snapshot.id, snapshot.name, State::Starting, "");

	if (!obs_output_start(output)) {
		const char *detail = obs_output_get_last_error(output);
		std::string message = "Démarrage de la sortie impossible";
		if (detail && *detail)
			message += std::string(" : ") + detail;
		setState(d.get(), State::Error, OBS_OUTPUT_ERROR, message);
		throw Error(message);
	}
}

void stopDestination(const DestinationPtr &d)
{
	std::lock_guard<std::mutex> op(d->opMutex);

	obs_output_t *output;
	State state;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		output = d->output;
		state = d->state;
	}
	if (!output)
		return;

	if (obs_output_active(output)) {
		obs_output_stop(output);
	} else if (state == State::Starting) {
		// Connexion en cours : obs_output_stop serait sans effet avant l'activation de la sortie.
		obs_output_force_stop(output);
	}
}

DestinationPtr findLocked(const std::string &id)
{
	for (const DestinationPtr &d : g_destinations) {
		if (d->id == id)
			return d;
	}
	return nullptr;
}

DestinationPtr require(obs_data_t *req)
{
	const std::string id = requireString(req, "id");
	std::lock_guard<std::mutex> lock(g_mutex);
	DestinationPtr d = findLocked(id);
	if (!d)
		throw Error("Destination introuvable : " + id);
	return d;
}

std::vector<DestinationPtr> snapshotList()
{
	std::lock_guard<std::mutex> lock(g_mutex);
	return g_destinations;
}

// --- Description JSON (jamais de clé de stream ici) -----------------------

void describeLocked(Destination &d, obs_data_t *out)
{
	obs_data_set_string(out, "id", d.id.c_str());
	obs_data_set_string(out, "name", d.name.c_str());
	obs_data_set_string(out, "platform", d.platform.c_str());
	obs_data_set_string(out, "server", d.server.c_str());
	obs_data_set_bool(out, "hasKey", !d.keyProtected.empty());
	obs_data_set_bool(out, "enabled", d.enabled);
	obs_data_set_string(out, "encoderMode", d.encoderMode.c_str());
	obs_data_set_string(out, "videoEncoder", d.videoEncoder.c_str());
	obs_data_set_string(out, "preset", d.preset.c_str());
	obs_data_set_string(out, "profile", d.profile.c_str());
	obs_data_set_int(out, "videoBitrate", d.videoBitrate);
	obs_data_set_int(out, "keyintSec", d.keyintSec);
	obs_data_set_int(out, "audioBitrate", d.audioBitrate);
	obs_data_set_int(out, "audioTrack", d.audioTrack);
	obs_data_set_int(out, "width", d.width);
	obs_data_set_int(out, "height", d.height);

	obs_data_set_string(out, "state", stateName(d.state));
	obs_data_set_string(out, "lastError", d.lastError.c_str());
	obs_data_set_int(out, "lastErrorCode", d.lastErrorCode);
	obs_data_set_string(out, "warning", d.warning.c_str());

	uint64_t totalBytes = 0;
	int framesTotal = 0, framesDropped = 0, connectMs = 0;
	double congestion = 0.0;
	if (d.output && (d.state == State::Live || d.state == State::Reconnecting)) {
		totalBytes = obs_output_get_total_bytes(d.output);
		framesTotal = obs_output_get_total_frames(d.output);
		framesDropped = obs_output_get_frames_dropped(d.output);
		congestion = obs_output_get_congestion(d.output);
		connectMs = obs_output_get_connect_time_ms(d.output);

		const uint64_t now = os_gettime_ns();
		if (d.sampleNs == 0) {
			d.sampleNs = now;
			d.sampleBytes = totalBytes;
		} else if (now - d.sampleNs >= 1000000000ULL) {
			const double seconds = static_cast<double>(now - d.sampleNs) / 1e9;
			const uint64_t delta = totalBytes >= d.sampleBytes ? totalBytes - d.sampleBytes : 0;
			d.kbps = static_cast<double>(delta) * 8.0 / 1000.0 / seconds;
			d.sampleNs = now;
			d.sampleBytes = totalBytes;
		}
	}
	obs_data_set_double(out, "kbps", d.kbps);
	obs_data_set_int(out, "totalBytes", static_cast<long long>(totalBytes));
	obs_data_set_int(out, "framesTotal", framesTotal);
	obs_data_set_int(out, "framesDropped", framesDropped);
	obs_data_set_double(out, "congestion", congestion);
	obs_data_set_int(out, "connectTimeMs", connectMs);
	obs_data_set_int(out, "uptimeSec",
			 d.liveSinceNs ? static_cast<long long>((os_gettime_ns() - d.liveSinceNs) / 1000000000ULL) : 0);
}

void describeMain(obs_data_t *out)
{
	OBSOutputAutoRelease main = obs_frontend_get_streaming_output();
	const bool active = main && obs_output_active(main);
	obs_data_set_bool(out, "active", active);
	obs_data_set_bool(out, "reconnecting", active && obs_output_reconnecting(main));

	// obs_frontend_get_streaming_service ne prend pas de référence.
	obs_service_t *service = obs_frontend_get_streaming_service();
	if (service) {
		obs_data_set_string(out, "serviceType", obs_service_get_id(service));
		OBSDataAutoRelease settings = obs_service_get_settings(service);
		obs_data_set_string(out, "serviceName", obs_data_get_string(settings, "service"));
		const char *server = obs_service_get_connect_info(service, OBS_SERVICE_CONNECT_INFO_SERVER_URL);
		obs_data_set_string(out, "server", server ? server : "");
		const char *key = obs_service_get_connect_info(service, OBS_SERVICE_CONNECT_INFO_STREAM_KEY);
		obs_data_set_bool(out, "hasKey", key && *key);
	}

	if (!active) {
		std::lock_guard<std::mutex> lock(g_mutex);
		g_mainSampleBytes = 0;
		g_mainSampleNs = 0;
		g_mainKbps = 0.0;
		obs_data_set_double(out, "kbps", 0.0);
		return;
	}

	const uint64_t totalBytes = obs_output_get_total_bytes(main);
	obs_data_set_int(out, "totalBytes", static_cast<long long>(totalBytes));
	obs_data_set_int(out, "framesTotal", obs_output_get_total_frames(main));
	obs_data_set_int(out, "framesDropped", obs_output_get_frames_dropped(main));
	obs_data_set_double(out, "congestion", obs_output_get_congestion(main));
	obs_data_set_int(out, "connectTimeMs", obs_output_get_connect_time_ms(main));

	obs_encoder_t *video = obs_output_get_video_encoder(main);
	if (video) {
		obs_data_set_string(out, "videoEncoder", obs_encoder_get_id(video));
		obs_data_set_string(out, "videoCodec", obs_encoder_get_codec(video));
		OBSDataAutoRelease encoderSettings = obs_encoder_get_settings(video);
		// 0 signifie « automatique » : souvent bien plus que les 2 s exigées par Twitch et YouTube.
		obs_data_set_int(out, "keyintSec", obs_data_get_int(encoderSettings, "keyint_sec"));
	}

	std::lock_guard<std::mutex> lock(g_mutex);
	const uint64_t now = os_gettime_ns();
	if (g_mainSampleNs == 0) {
		g_mainSampleNs = now;
		g_mainSampleBytes = totalBytes;
	} else if (now - g_mainSampleNs >= 1000000000ULL) {
		const double seconds = static_cast<double>(now - g_mainSampleNs) / 1e9;
		const uint64_t delta = totalBytes >= g_mainSampleBytes ? totalBytes - g_mainSampleBytes : 0;
		g_mainKbps = static_cast<double>(delta) * 8.0 / 1000.0 / seconds;
		g_mainSampleNs = now;
		g_mainSampleBytes = totalBytes;
	}
	obs_data_set_double(out, "kbps", g_mainKbps);
}

// Lance une action sur plusieurs destinations sans qu'un échec n'empêche les suivantes.
template<typename Action> void forEachSafely(const std::vector<DestinationPtr> &list, Action action)
{
	for (const DestinationPtr &d : list) {
		try {
			action(d);
		} catch (const std::exception &e) {
			oc_log(LOG_WARNING, "destination « %s » : %s", d->name.c_str(), e.what());
			bool alreadyError = false;
			{
				std::lock_guard<std::mutex> lock(g_mutex);
				alreadyError = d->state == State::Error;
			}
			if (!alreadyError)
				setState(d.get(), State::Error, OBS_OUTPUT_ERROR, e.what());
		}
	}
}

void stopLinkedDestinations(void *)
{
	if (g_shuttingDown)
		return;

	// Une destination partagée dépend du stream principal : elle s'arrête toujours avec lui.
	std::vector<DestinationPtr> linked;
	for (const DestinationPtr &d : snapshotList()) {
		std::lock_guard<std::mutex> lock(g_mutex);
		if (d->enabled || d->encoderMode == "shared")
			linked.push_back(d);
	}
	forEachSafely(linked, stopDestination);
}

} // namespace

// --- Module ---------------------------------------------------------------

void load()
{
	char *path = obs_module_config_path("destinations.json");
	if (!path)
		return;
	g_configPath = path;
	bfree(path);

	char *directory = obs_module_config_path("");
	if (directory) {
		os_mkdirs(directory);
		bfree(directory);
	}

	OBSDataAutoRelease root = obs_data_create_from_json_file_safe(g_configPath.c_str(), ".bak");
	if (!root)
		return;

	OBSDataArrayAutoRelease array = obs_data_get_array(root, "destinations");
	const size_t count = array ? obs_data_array_count(array) : 0;

	std::lock_guard<std::mutex> lock(g_mutex);
	for (size_t i = 0; i < count; i++) {
		OBSDataAutoRelease item = obs_data_array_item(array, i);
		auto d = std::make_shared<Destination>();
		d->id = obs_data_get_string(item, "id");
		if (d->id.empty())
			d->id = newId();
		d->keyProtected = obs_data_get_string(item, "keyProtected");
		d->encoderSettingsJson = obs_data_get_string(item, "encoderSettingsJson");
		applyConfig(*d, item);
		g_destinations.push_back(d);
	}
	oc_log(LOG_INFO, "%d destination(s) multistream chargée(s)", static_cast<int>(count));
}

void shutdown()
{
	g_shuttingDown = true;
	const std::vector<DestinationPtr> list = snapshotList();

	for (const DestinationPtr &d : list) {
		std::lock_guard<std::mutex> op(d->opMutex);
		obs_output_t *output;
		{
			std::lock_guard<std::mutex> lock(g_mutex);
			output = d->output;
		}
		if (output && obs_output_active(output))
			obs_output_force_stop(output);
		teardownRuntime(*d);
	}

	std::lock_guard<std::mutex> lock(g_mutex);
	g_destinations.clear();
}

void onFrontendEvent(enum obs_frontend_event event)
{
	if (g_shuttingDown)
		return;

	if (event == OBS_FRONTEND_EVENT_STREAMING_STARTED) {
		std::vector<DestinationPtr> linked;
		for (const DestinationPtr &d : snapshotList()) {
			std::lock_guard<std::mutex> lock(g_mutex);
			if (d->enabled)
				linked.push_back(d);
		}
		forEachSafely(linked, startDestination);
	} else if (event == OBS_FRONTEND_EVENT_STREAMING_STOPPING || event == OBS_FRONTEND_EVENT_STREAMING_STOPPED) {
		// Couper une sortie encore en train de se connecter peut bloquer plusieurs secondes :
		// jamais sur le thread de l'interface d'OBS, qui gèlerait.
		obs_queue_task(OBS_TASK_DESTROY, stopLinkedDestinations, nullptr, false);
	}
}

// --- Requêtes vendor ------------------------------------------------------

void handleList(obs_data_t *, obs_data_t *res)
{
	OBSDataArrayAutoRelease array = obs_data_array_create();
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		for (const DestinationPtr &d : g_destinations) {
			OBSDataAutoRelease item = obs_data_create();
			describeLocked(*d, item);
			obs_data_array_push_back(array, item);
		}
	}
	obs_data_set_array(res, "destinations", array);

	OBSDataAutoRelease main = obs_data_create();
	describeMain(main);
	obs_data_set_obj(res, "main", main);
}

void handleMainStream(obs_data_t *, obs_data_t *res)
{
	OBSDataAutoRelease main = obs_data_create();
	describeMain(main);
	obs_data_set_obj(res, "main", main);
}

void handleAdd(obs_data_t *req, obs_data_t *res)
{
	auto d = std::make_shared<Destination>();
	d->id = newId();
	applyConfig(*d, req);
	validate(*d);

	const char *key = obs_data_get_string(req, "key");
	if (key && *key)
		d->keyProtected = secure::protect(key);

	{
		std::lock_guard<std::mutex> lock(g_mutex);
		for (const DestinationPtr &other : g_destinations) {
			if (other->name == d->name)
				throw Error("Une destination porte déjà le nom « " + d->name + " ».");
		}
		g_destinations.push_back(d);
		saveLocked();
		OBSDataAutoRelease item = obs_data_create();
		describeLocked(*d, item);
		obs_data_set_obj(res, "destination", item);
	}
	emitListChanged();
}

void handleUpdate(obs_data_t *req, obs_data_t *res)
{
	DestinationPtr d = require(req);

	{
		std::lock_guard<std::mutex> lock(g_mutex);
		const bool running = d->state == State::Starting || d->state == State::Live ||
				     d->state == State::Reconnecting || d->state == State::Stopping;

		Destination candidate;
		candidate.name = d->name;
		candidate.platform = d->platform;
		candidate.server = d->server;
		candidate.enabled = d->enabled;
		candidate.encoderMode = d->encoderMode;
		candidate.videoEncoder = d->videoEncoder;
		candidate.preset = d->preset;
		candidate.profile = d->profile;
		candidate.encoderSettingsJson = d->encoderSettingsJson;
		candidate.videoBitrate = d->videoBitrate;
		candidate.keyintSec = d->keyintSec;
		candidate.audioBitrate = d->audioBitrate;
		candidate.audioTrack = d->audioTrack;
		candidate.width = d->width;
		candidate.height = d->height;
		applyConfig(candidate, req);
		validate(candidate);

		// Seuls le nom et le lien avec le stream principal peuvent changer pendant un direct.
		const bool technicalChange = candidate.server != d->server || candidate.encoderMode != d->encoderMode ||
					     candidate.videoEncoder != d->videoEncoder || candidate.preset != d->preset ||
					     candidate.profile != d->profile ||
					     candidate.encoderSettingsJson != d->encoderSettingsJson ||
					     candidate.videoBitrate != d->videoBitrate ||
					     candidate.keyintSec != d->keyintSec ||
					     candidate.audioBitrate != d->audioBitrate ||
					     candidate.audioTrack != d->audioTrack || candidate.width != d->width ||
					     candidate.height != d->height;
		if (running && technicalChange)
			throw Error("Arrête d'abord cette destination pour changer son serveur ou son encodeur.");

		for (const DestinationPtr &other : g_destinations) {
			if (other != d && other->name == candidate.name)
				throw Error("Une destination porte déjà le nom « " + candidate.name + " ».");
		}

		d->name = candidate.name;
		d->platform = candidate.platform;
		d->server = candidate.server;
		d->enabled = candidate.enabled;
		d->encoderMode = candidate.encoderMode;
		d->videoEncoder = candidate.videoEncoder;
		d->preset = candidate.preset;
		d->profile = candidate.profile;
		d->encoderSettingsJson = candidate.encoderSettingsJson;
		d->videoBitrate = candidate.videoBitrate;
		d->keyintSec = candidate.keyintSec;
		d->audioBitrate = candidate.audioBitrate;
		d->audioTrack = candidate.audioTrack;
		d->width = candidate.width;
		d->height = candidate.height;
		saveLocked();

		OBSDataAutoRelease item = obs_data_create();
		describeLocked(*d, item);
		obs_data_set_obj(res, "destination", item);
	}
	emitListChanged();
}

void handleRemove(obs_data_t *req, obs_data_t *)
{
	DestinationPtr d = require(req);
	stopDestination(d);

	{
		std::lock_guard<std::mutex> op(d->opMutex);
		obs_output_t *output;
		{
			std::lock_guard<std::mutex> lock(g_mutex);
			output = d->output;
		}
		if (output && obs_output_active(output))
			obs_output_force_stop(output);
		teardownRuntime(*d);
	}

	{
		std::lock_guard<std::mutex> lock(g_mutex);
		g_destinations.erase(std::remove(g_destinations.begin(), g_destinations.end(), d),
				     g_destinations.end());
		saveLocked();
	}
	emitListChanged();
}

void handleSetKey(obs_data_t *req, obs_data_t *)
{
	DestinationPtr d = require(req);
	const char *key = obs_data_get_string(req, "key");
	const std::string protectedKey = (key && *key) ? secure::protect(key) : "";

	{
		std::lock_guard<std::mutex> lock(g_mutex);
		d->keyProtected = protectedKey;
		saveLocked();
	}
	emitListChanged();
}

void handleStart(obs_data_t *req, obs_data_t *)
{
	startDestination(require(req));
}

void handleStop(obs_data_t *req, obs_data_t *)
{
	stopDestination(require(req));
}

void handleStartAll(obs_data_t *, obs_data_t *res)
{
	const std::vector<DestinationPtr> list = snapshotList();
	std::vector<DestinationPtr> enabled;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		for (const DestinationPtr &d : list) {
			if (d->enabled)
				enabled.push_back(d);
		}
	}

	if (obs_frontend_streaming_active()) {
		forEachSafely(enabled, startDestination);
		obs_data_set_bool(res, "mainStarting", false);
	} else {
		// Le signal STREAMING_STARTED démarrera toutes les destinations actives.
		obs_frontend_streaming_start();
		obs_data_set_bool(res, "mainStarting", true);
	}
	obs_data_set_int(res, "destinationCount", static_cast<long long>(enabled.size()));
}

void handleStopAll(obs_data_t *req, obs_data_t *)
{
	forEachSafely(snapshotList(), stopDestination);

	const bool includeMain = !obs_data_has_user_value(req, "includeMain") || obs_data_get_bool(req, "includeMain");
	if (includeMain && obs_frontend_streaming_active())
		obs_frontend_streaming_stop();
}

} // namespace oc::multistream
