/**
 * Web 端访问令牌登录页。`serve-web` 开启访问令牌后，任意 REST 调用收到 401 都会把
 * `webAuthRequired` 翻真，`App.tsx` 用本页替换整个主界面。登录成功后令牌写入
 * localStorage 并刷新页面，由启动流程重新拉取数据。
 */
import { useState, type FormEvent, type KeyboardEvent } from 'react';
import { Eye, EyeOff, Loader2 } from 'lucide-react';
import { useAppStore } from '@/stores/app-store';
import { AppIcon } from '@/components/ui/app-icon';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { cn, focusRing } from '@/lib/utils';

export function WebAuthScreen() {
  const webAuthError = useAppStore((s) => s.webAuthError);
  const webAuthSubmitting = useAppStore((s) => s.webAuthSubmitting);
  const submitWebToken = useAppStore((s) => s.submitWebToken);
  const clearWebAuthError = useAppStore((s) => s.clearWebAuthError);

  const [token, setToken] = useState('');
  const [showToken, setShowToken] = useState(false);

  const onSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const ok = await submitWebToken(token);
    if (ok) window.location.reload();
  };

  // 中文输入法候选确认会派发 Enter；组合输入期间不提交表单。
  const onKeyDown = (e: KeyboardEvent<HTMLFormElement>) => {
    if (e.key === 'Enter' && e.nativeEvent.isComposing) e.preventDefault();
  };

  return (
    <div
      data-testid="web-auth-screen"
      className="flex h-full min-h-0 w-full flex-col overflow-hidden bg-background"
    >
      <header className="flex h-11 shrink-0 select-none items-center gap-2 border-b border-border bg-card/50 px-3">
        <AppIcon className="h-6 w-6" />
        <span className="text-sm font-semibold tracking-tight">Simple Post</span>
      </header>
      <main className="flex min-h-0 flex-1 items-center justify-center overflow-y-auto p-6">
        <div className="w-full max-w-sm space-y-6">
          <div className="space-y-3 text-center">
            <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-lg bg-linear-to-br from-primary to-hue-project shadow-lg">
              <AppIcon className="h-7 w-7" />
            </div>
            <div className="space-y-1">
              <h1 id="web-auth-title" className="text-2xl font-semibold tracking-tight">
                输入访问令牌
              </h1>
              <p className="text-sm text-muted-foreground">
                此服务已启用访问令牌保护。请输入服务端配置的{' '}
                <code className="rounded bg-muted px-1 font-mono text-xs">
                  SIMPLE_POST_WEB_PASSWORD
                </code>{' '}
                令牌以继续。
              </p>
            </div>
          </div>

          <form
            onSubmit={onSubmit}
            onKeyDown={onKeyDown}
            aria-labelledby="web-auth-title"
            className="space-y-4"
          >
            <div className="space-y-1">
              <label
                htmlFor="web-auth-token"
                className="block text-xs font-medium text-muted-foreground"
              >
                访问令牌
              </label>
              <div className="relative">
                <Input
                  id="web-auth-token"
                  name="token"
                  type={showToken ? 'text' : 'password'}
                  value={token}
                  onChange={(e) => {
                    setToken(e.target.value);
                    clearWebAuthError();
                  }}
                  placeholder="粘贴访问令牌"
                  autoComplete="current-password"
                  autoFocus
                  spellCheck={false}
                  required
                  aria-invalid={webAuthError ? true : undefined}
                  aria-describedby={webAuthError ? 'web-auth-error' : undefined}
                  disabled={webAuthSubmitting}
                  className={cn('h-9 pr-9 font-mono text-sm', webAuthError && 'border-destructive')}
                />
                <button
                  type="button"
                  onClick={() => setShowToken((v) => !v)}
                  aria-label={showToken ? '隐藏令牌' : '显示令牌'}
                  aria-pressed={showToken}
                  className={cn(
                    'absolute inset-y-0 right-0 flex w-9 items-center justify-center rounded-md text-muted-foreground transition-colors hover:text-foreground',
                    focusRing,
                  )}
                >
                  {showToken ? (
                    <EyeOff className="h-4 w-4" aria-hidden />
                  ) : (
                    <Eye className="h-4 w-4" aria-hidden />
                  )}
                </button>
              </div>
            </div>

            {webAuthError && (
              <p
                id="web-auth-error"
                role="alert"
                aria-live="assertive"
                className="text-xs text-destructive"
              >
                {webAuthError}
              </p>
            )}

            <Button type="submit" className="w-full" disabled={webAuthSubmitting}>
              {webAuthSubmitting && <Loader2 className="h-4 w-4 animate-spin" aria-hidden />}
              登录
            </Button>
          </form>
        </div>
      </main>
    </div>
  );
}
