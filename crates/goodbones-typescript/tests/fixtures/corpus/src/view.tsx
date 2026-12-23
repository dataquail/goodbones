import { useState } from "@corpus/view";
export const View = () => {
  const [state] = useState(0);
  return <div onClick={() => handle()}>{state}{render()}</div>;
};
