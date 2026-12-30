/**
 * 访问令牌切片 —— web 形态的 401 闸门与令牌登录。
 *
 * `serve-web` 配置访问令牌后，所有 `/api/*` 请求都要带 `Authorization: Bearer <token>`。
 * REST 层收到 401 时调 `noteUnauthorizedResponse`，经 `onUnauthorized` 把 `webAuthRequired`
 * 翻真，`App.tsx` 据此把整个主界面换成令牌登录页。
 */
import type { StateCreator } from 'zustand';
import { onUnauthorized, verifyWebBearer, writeBearerToStorage } from '@/lib/tauri-commands';
import type { AppState } from './app-store';

export interface AuthSliceState {
  /** web 形态下服务端要求 bearer 且当前没有有效令牌；为 true 时 App 渲染令牌登录页。 */
  webAuthRequired: boolean;
  /** 令牌登录提交中：按钮禁用并显示 spinner。 */
  webAuthSubmitting: boolean;
  /** 最近一次令牌登录失败的中文原因；没有错误时为 `null`。 */
  webAuthError: string | null;
}

export interface AuthSliceActions {
  /** 401 响应把界面切到令牌登录页；同时清掉上一次登录错误。 */
  markWebAuthRequired: () => void;
  /** 清掉令牌登录页上的错误提示（用户改输入时调）。 */
  clearWebAuthError: () => void;
  /**
   * 校验并保存访问令牌。成功返回 `true`，调用方随后刷新页面重跑 bootstrap；
   * 失败返回 `false`，原因落在 `webAuthError`，登录页保持打开。
   */
  submitWebToken: (token: string) => Promise<boolean>;
}

export type AuthSlice = AuthSliceState & AuthSliceActions;

export const createAuthSlice: StateCreator<AppState, [], [], AuthSlice> = (set, get) => {
  // 401 从任何 REST 调用回来都切到登录页。store 工厂只在 app-store 建实例时跑一次，
  // 故这里只注册一个监听。
  onUnauthorized(() => {
    get().markWebAuthRequired();
  });

  return {
    webAuthRequired: false,
    webAuthSubmitting: false,
    webAuthError: null,

    markWebAuthRequired: () => {
      set({ webAuthRequired: true, webAuthSubmitting: false, webAuthError: null });
    },

    clearWebAuthError: () => {
      if (get().webAuthError !== null) set({ webAuthError: null });
    },

    submitWebToken: async (raw) => {
      const token = raw.trim();
      if (token === '') {
        set({ webAuthError: '请输入访问令牌' });
        return false;
      }
      set({ webAuthSubmitting: true, webAuthError: null });
      try {
        const result = await verifyWebBearer(token);
        if (!result.ok) {
          set({
            webAuthSubmitting: false,
            webAuthError:
              result.status === 401 || result.status === 403
                ? '访问令牌无效，请检查后重试'
                : `令牌验证失败（HTTP ${result.status}）`,
          });
          return false;
        }
        writeBearerToStorage(token);
        set({ webAuthRequired: false, webAuthSubmitting: false, webAuthError: null });
        return true;
      } catch {
        set({
          webAuthSubmitting: false,
          webAuthError: '无法连接到服务器，请检查网络后重试',
        });
        return false;
      }
    },
  };
};
