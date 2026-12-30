"""Optional local detector with a transparent, deterministic fallback."""

import warnings


def crop(image, use_ai=False):
    width = min(image.width, round(image.height / 1.42))
    height = min(image.height, round(width * 1.42))
    left = max(0, image.width - width)
    status = {"applied": False, "engine": "default", "reason": "未请求 AI 裁剪"}
    if use_ai:
        try:
            from slimeface import detectRGB

            with warnings.catch_warnings():
                warnings.simplefilter("ignore", UserWarning)
                faces = detectRGB(image.width, image.height, image.tobytes())
            if faces:
                x, _, face_width, _, _ = max(faces, key=lambda face: face[4])
                left = max(
                    0, min(image.width - width, round(x + face_width / 2 - width / 2))
                )
                status = {
                    "applied": True,
                    "engine": "slimeface",
                    "reason": "已按人脸位置裁剪",
                }
            else:
                status["reason"] = "未检测到人脸，已使用默认裁剪"
        except ImportError:
            status["reason"] = "AI 引擎未安装，已使用默认裁剪"
        except Exception as error:
            status["reason"] = f"AI 引擎出错（{type(error).__name__}），已使用默认裁剪"
    return image.crop((left, 0, left + width, height)), status
