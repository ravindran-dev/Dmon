#pragma once

#include <cstdint>

struct CameraLayout {
    int wide;
    int compact;
    int railWidth;
    int studioWidth;
    int standbyMaximum;
    int showFilmstrip;
};

enum ModeTools : std::uint32_t {
    PhotoTools = 1, VideoTools = 2, PortraitTools = 4, ScanTools = 8, QrTools = 16
};

enum class StandbyState : int { Ready, Starting, Unavailable, Failed, Live };

extern "C" CameraLayout dmon_camera_layout(int width, int height, bool fullscreen, bool compact, bool live);
extern "C" std::uint32_t dmon_camera_mode_tools(int mode);
extern "C" StandbyState dmon_camera_standby(bool ready, bool requested, bool available, bool failed);
