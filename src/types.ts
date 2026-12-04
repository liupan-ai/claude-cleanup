export type CheckStatus = "OK" | "WARN" | "INFO" | "SKIP";

export interface CheckResult {
  id: string;
  section: string;
  item: string;
  status: CheckStatus;
  detail: string;
  cleanable: boolean;
  /** 涉及的文件/目录绝对路径或注册表路径文本；环境变量类为空 */
  path?: string | null;
}

export interface CleanResult {
  id: string;
  item: string;
  success: boolean;
  message: string;
}

/** 检查项静态元数据：启动时渲染骨架列表 */
export interface CheckItemMeta {
  id: string;
  section: string;
  item: string;
  cleanable: boolean;
  path?: string | null;
}
