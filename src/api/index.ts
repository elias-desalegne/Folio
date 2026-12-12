import { explorerApi } from './explorerApi';
import { workstationApi } from './workstationApi';
import { phoneApi, syncMediaProxyFromStatus } from './phoneApi';

export { explorerApi, workstationApi, phoneApi, syncMediaProxyFromStatus };

export const api = {
  ...explorerApi,
  ...workstationApi,
  ...phoneApi,
};
